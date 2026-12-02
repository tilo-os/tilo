//! Merge rules, effect discipline, effect classes and capability sets.

use crate::common::{
    codes, compile_body as compile, compile_fixture, compile_with, todo_meta, validate,
};
use tilolang::types::{EffectClass, MergeKind};

tilo_test_env::scenario! {
    /// Merge rules and who may mutate.
    fn merge_rules_decide_how_a_field_is_written;

    phase counter_takes_plus_equals_and_register_does_not;
    // USER REQUIREMENT (2026-10-20): "The compiler rejects mutations that would lose intent, for
    // example `+=` on a `register`."
    {
        let ok =
            "type C {\n    n: Int merge counter\n}\naction a(c: C) {\n    c.n += 1\n    c.n -= 2\n}";
        assert!(codes(ok).is_empty());
        let bad = "type C {\n    n: Int\n}\naction a(c: C) {\n    c.n += 1\n}";
        assert_eq!(codes(bad), vec!["E030"]);
    }

    phase writing_the_read_and_write_out_is_refused_on_a_register;
    // A register written from itself recomputes wherever the change is applied, so the read and the write
    // written out are refused as `+=` is.
    {
        assert_eq!(
            codes("type C {\n    n: Int\n}\naction a(c: C) {\n    c.n = c.n + 1\n}"),
            vec!["E039"]
        );
    }

    phase text_assignment_is_a_splice_and_a_register_text_is_an_atom;
    {
        let c = compile(
            "type T {\n    body: Text\n    tag: Text merge register\n}\naction a(t: T) {\n    t.body = \"x\"\n    t.tag = \"y\"\n}",
        );
        let fields = &c.meta.types[0].fields;
        assert_eq!(fields[0].merge, MergeKind::Text);
        assert_eq!(fields[1].merge, MergeKind::Register);
    }

    phase a_record_value_a_local_holds_is_edited_as_a_value;
    // A record built with its fields, read from text or taken out of a list is a value: a fn sets
    // its fields as it set them building it, and the local takes a copy of its own first so no
    // other name for the value sees the change. A resource's field set is still the store's.
    {
        let types = "type P {\n    name: Text\n    n: Int\n    tags: List<Text>\n}\ntype Box {\n    ps: Collection<P>\n    title: Text\n}\n";
        let fns = "fn renamed(found: List<P>) -> P {\n    if let p = found.first() {\n        p.name = \"x\"\n        p.n += 2\n        p.tags = [\"a\"]\n        p\n    } else {\n        P(name: \"\", n: 0, tags: [])\n    }\n}\nfn decoded(t: Text) -> P {\n    match json.decode<P>(t) {\n        .ok(p) => {\n            p.name = \"read\"\n            p\n        }\n        .err(why) => P(name: why, n: 0, tags: []),\n    }\n}\nfn built() -> P {\n    let p = P(name: \"a\", n: 1, tags: [])\n    p.n -= 1\n    p\n}\n";
        let action = "action keep(b: Box, found: List<P>) {\n    for f in found {\n        f.name = \"kept\"\n        b.ps.insert(f)\n    }\n    b.title = \"kept\"\n}\n";
        let c = compile(&format!("{types}{fns}{action}"));
        validate(&c.wasm);
        // A fn is handed its parameters, resources as often as not: only an action changes them.
        assert_eq!(
            codes(&format!("{types}fn f(p: P) -> P {{\n    p.name = \"x\"\n    p\n}}")),
            vec!["E040"]
        );
        // A field of resources starts empty on a record value; only an action's methods fill it.
        assert_eq!(
            codes(&format!("{types}fn f(other: Box) -> Box {{\n    let b = Box(title: \"t\")\n    b.ps = other.ps\n    b\n}}")),
            vec!["E033"]
        );
    }

    phase a_record_value_of_its_type_is_handed_to_an_action;
    // A record a decode answered, one built with its fields, or one taken out of a list of values
    // is a value of its declared type with no id. An action's parameter of that type takes it,
    // and the action reads it; a write to its fields fails there, since it names no resource.
    {
        let types = "type P {\n    name: Text\n}\ntype Box {\n    ps: Collection<P>\n}\n";
        let action = "action adopt(b: Box, p: P) {\n    b.ps.insert(p)\n}\n";
        let decoded = "action keep(b: Box, t: Text) {\n    match json.decode<P>(t) {\n        .ok(p) => adopt(b, p),\n        .err(_) => {}\n    }\n}\n";
        assert_eq!(
            codes(&format!("{types}{action}{decoded}")),
            Vec::<String>::new()
        );
        // A record built here is one too.
        let built = "action keep(b: Box) {\n    adopt(b, P(name: \"x\"))\n}\n";
        assert_eq!(codes(&format!("{types}{action}{built}")), Vec::<String>::new());
        // So is an item taken out of a list of values.
        let listed = "action keep(b: Box, t: Text) {\n    let ps = [P(name: t)]\n    if let p = ps.first() {\n        adopt(b, p)\n    }\n}\n";
        assert_eq!(codes(&format!("{types}{action}{listed}")), Vec::<String>::new());
        // What the store holds passes: a parameter, what an insert made, and what it finds.
        let held = "action keep(b: Box, p: P) {\n    let made = b.ps.insert(P(name: \"x\"))\n    adopt(b, made)\n    adopt(b, p)\n    if let f = b.ps.find(x -> x.name == \"x\") {\n        adopt(b, f)\n    }\n}\n";
        assert_eq!(codes(&format!("{types}{action}{held}")), Vec::<String>::new());
    }

    phase a_view_cannot_mutate;
    {
        let src = "type C {\n    items: Collection<C>\n}\nview v(c: C) {\n    let x = c.items.insert(C())\n    text(\"x\")\n}";
        assert_eq!(codes(src), vec!["E040"]);
    }
}

tilo_test_env::scenario! {
    /// Effect classes, capability sets and what a view or an action reaches.
    fn effect_classes_and_reach_follow_the_actions_called;

    phase a_view_presses_a_foreign_action_on_a_resource_named_by_its_id;
    {
        let got = crate::common::codes_with(
            "use so.tilo.todo as todo\ntype S {\n    key: Text\n}\nview v(s: S) {\n    \
         ui.Button(\"Done\") {\n        on press: todo.toggle(resource(s.key, of: todo.Todo))\n    }\n}",
            &[todo_meta()],
        );
        assert_eq!(got, Vec::<String>::new());
    }

    phase resource_of_takes_another_packages_type;
    {
        let own = crate::common::codes_with(
            "type S {\n    key: Text\n}\nfn f(s: S) -> S {\n    return resource(s.key, of: S)\n}",
            &[],
        );
        assert_eq!(own, vec!["E022"]);
        let typed = crate::common::codes_with(
            "use so.tilo.todo as todo\nfn f(id: Text) -> todo.TodoList {\n    return resource(id, of: todo.Todo)\n}",
            &[todo_meta()],
        );
        assert_eq!(
            typed,
            vec!["E020"],
            "a `todo.Todo` is not a `todo.TodoList`"
        );
    }

    phase an_action_may_call_its_own_actions;
    {
        let src = "type C {\n    n: Int merge counter\n}\naction inner(c: C) {\n    c.n += 1\n}\naction outer(c: C) {\n    inner(c)\n    inner(c)\n}";
        let c = compile(src);
        let outer = c
            .meta
            .actions
            .iter()
            .find(|a| a.name == "outer")
            .expect("outer");
        assert_eq!(outer.class, EffectClass::Undoable);
        assert!(outer.reaches.iter().any(|r| r.name == "inner" && r.own));
    }

    phase effect_classes_are_derived;
    {
        let src = "type C {\n    n: Int merge counter\n    t: Text\n}\n\
        action peek(c: C) -> Int {\n    return c.n\n}\n\
        action bump(c: C) {\n    c.n += 1\n}\n\
        action send(c: C) {\n    outside(\"post\", c.t)\n}\n\
        action both(c: C) {\n    bump(c)\n    send(c)\n}\n\
        action indirect(c: C) {\n    peek(c)\n}";
        let c = compile(src);
        let class = |n: &str| {
            c.meta
                .actions
                .iter()
                .find(|a| a.name == n)
                .expect("action")
                .class
        };
        assert_eq!(class("peek"), EffectClass::Read);
        assert_eq!(class("bump"), EffectClass::Undoable);
        assert_eq!(class("send"), EffectClass::Outside);
        assert_eq!(class("both"), EffectClass::Outside);
        assert_eq!(class("indirect"), EffectClass::Read);
    }

    phase a_view_reaches_the_actions_its_buttons_apply;
    {
        let c = compile_fixture("counter.tl", &[]);
        let inc = c
            .meta
            .actions
            .iter()
            .find(|a| a.name == "increment")
            .expect("increment");
        assert_eq!(inc.class, EffectClass::Undoable);
        let view = &c.meta.views[0];
        assert_eq!(view.reaches.len(), 1);
        assert_eq!(view.reaches[0].action, inc.id);
        assert!(view.reaches[0].own);
        assert_eq!(view.reaches[0].class, EffectClass::Undoable);
        assert_eq!(view.anchors.len(), 1);
        assert_eq!(view.anchors[0].name, "plus");
    }

    phase an_action_reaches_foreign_actions_with_their_class;
    {
        let todo = todo_meta();
        let c = compile_with(
            &crate::common::fixture("cleanup.tl"),
            std::slice::from_ref(&todo),
        )
        .expect("compiles");
        let action = &c.meta.actions[0];
        let remove = todo
            .actions
            .iter()
            .find(|a| a.name == "remove")
            .expect("remove");
        assert_eq!(action.reaches.len(), 2);
        let reached = action
            .reaches
            .iter()
            .find(|r| r.action == remove.id)
            .expect("the todo app's remove");
        assert_eq!(reached.app, "so.tilo.todo");
        assert!(!reached.own);
        assert!(
            action
                .reaches
                .iter()
                .any(|r| r.name == "clear_done" && r.own),
            "and itself"
        );
        assert_eq!(action.class, EffectClass::Undoable);
        assert_eq!(action.result.as_deref(), Some("Int"));
        // The view applies the action; the action is own.
        let view = &c.meta.views[0];
        assert!(view.reaches.iter().any(|r| r.name == "clear_done" && r.own));
    }

    phase the_view_of_the_todo_app_reaches_its_actions;
    {
        let c = compile_fixture("todo.tl", &[]);
        let view = &c.meta.views[0];
        let names: Vec<&str> = view.reaches.iter().map(|r| r.name.as_str()).collect();
        assert!(
            names.contains(&"remove") && names.contains(&"add"),
            "{names:?}"
        );
    }

    phase own_and_foreign_types_keep_their_apps;
    {
        let todo = todo_meta();
        let c = compile_with(&crate::common::fixture("cleanup.tl"), &[todo]).expect("compiles");
        let param = &c.meta.actions[0].params[0];
        assert_eq!(param.ty, "so.tilo.todo.TodoList");
    }
}

tilo_test_env::scenario! {
    /// Lambdas, options, enums, blocks, invocations and anchors.
    fn lambdas_options_enums_and_blocks_are_checked_expressions;

    phase lambdas_are_inlined_and_restricted;
    {
        let ok = "fn f(l: List<Int>) -> Int {\n    let ys = l.filter(x -> x > 1).map(x -> x * 2)\n    return ys.count(x -> x > 2)\n}\nfn g(l: List<Int>) -> Bool {\n    return l.any(x -> x == 1) and l.all(x -> x > 0)\n}\nfn h(l: List<Int>) -> Option<Int> {\n    return l.find(x -> x == 2)\n}";
        assert!(codes(ok).is_empty());
        assert_eq!(
            codes("fn f() -> Int {\n    let g = x -> x\n    return 1\n}"),
            vec!["E050"]
        );
    }

    phase options_records_and_text_interpolation_check;
    {
        let src = "type T {\n    name: Text\n    n: Int\n    o: Option<Int>\n}\nfn f(t: T) -> Text {\n    let x: Option<Int> = .none\n    if t.o == .none {\n        let shown = match t.o {\n            .some(v) => v,\n            .none => 3,\n        }\n        return \"none {t.n} {t.name} {shown}\"\n    }\n    return \"{x == .some(2)} {t == t}\"\n}";
        assert!(codes(src).is_empty(), "{:?}", codes(src));
    }

    phase a_case_literal_reads_the_element_type_of_its_list_and_map;
    {
        let src = "enum Currency {\n    usd\n    eur\n}\nfn f() -> List<Currency> {\n    let all: List<Currency> = [.usd, .eur]\n    all\n}\nfn g() -> List<Currency> {\n    let names: List<Text> = [\"a\"]\n    names.map(n -> .usd)\n}\n";
        assert!(codes(src).is_empty(), "{:?}", codes(src));
    }

    phase options_are_taken_apart_only_by_match;
    // USER REQUIREMENT (2026-10-20): "Remove the old `none` literal, `is_some`, `.value`/unwrap-style
    // access from the surface language".
    {
        let head = "type T {\n    o: Option<Int>\n}\n";
        for body in [
            "fn f(t: T) -> Bool {\n    return t.o.is_some()\n}",
            "fn f(t: T) -> Int {\n    return t.o.unwrap()\n}",
            "fn f(t: T) -> Int {\n    return t.o.unwrap_or(1)\n}",
            "fn f(t: T) -> Int {\n    return t.o.value\n}",
        ] {
            let got = codes(&format!("{head}{body}"));
            assert!(!got.is_empty(), "accepted: {body}");
        }
        assert_eq!(
            codes("fn f() -> Option<Int> {\n    return none\n}"),
            vec!["E065"],
            "`none` is no longer a literal: it is the variant `.none`"
        );
    }

    phase enums_build_from_dot_literals_and_match_takes_them_apart;
    // An enum's cases are plain names; values are dot literals resolved from the expected type.
    {
        let src = format!(
            "{SHAPES}type Pic {{\n    shape: Shape\n    last: Option<Shape>\n}}\nfn area(s: Shape) -> Int {{\n    match s {{\n        .dot => 0,\n        .line => 1,\n        .box => {{\n            let a = 2 * 2\n            a\n        }}\n    }}\n}}\nfn make(big: Bool) -> Shape {{\n    if big {{ .box }} else {{ .line }}\n}}\nfn named() -> Int {{\n    let s = Shape.box\n    let d = Shape.dot\n    if s == d {{\n        return 0\n    }}\n    area(s)\n}}\naction draw(p: Pic) {{\n    p.last = .some(p.shape)\n    p.shape = .dot\n}}"
        );
        assert!(codes(&src).is_empty(), "{:?}", codes(&src));
    }

    phase an_enum_field_is_a_register_with_its_first_variant_as_default;
    {
        let c = crate::common::compile_body(&format!(
            "{SHAPES}type Pic {{\n    shape: Shape\n    other: Shape = .line\n}}"
        ));
        let pic = c.meta.types.iter().find(|t| t.name == "Pic").expect("Pic");
        let shape = &pic.fields[0];
        assert_eq!(shape.ty, "enum Shape");
        assert_eq!(shape.merge, tilolang::types::MergeKind::Register);
        let default = shape.default.clone().expect("a default");
        assert_eq!(default["variant"], c.ids.get("Shape.dot").expect("an id"));
        let other = pic.fields[1].default.clone().expect("a default");
        assert_eq!(other["variant"], c.ids.get("Shape.line").expect("an id"));
        assert_eq!(c.meta.enums[0].variants.len(), 3);
    }

    phase if_and_blocks_are_expressions;
    // USER REQUIREMENT (2026-10-20): "One `if`: `if cond { ... } else { ... }` is an expression whose
    // value is the block's last expression (also usable as a statement and inside view blocks,
    // where branches yield UI). Remove `if ... then ... else ...`. Blocks as expressions in general
    // (last expression is the value)."
    {
        let src = "fn pick(b: Bool) -> Text {\n    let t = if b { \"yes\" } else { \"no\" }\n    let n = {\n        let a = 2\n        a * 2\n    }\n    if n > 3 {\n        t\n    } else {\n        \"small\"\n    }\n}\nview v(b: Bool) {\n    if b {\n        text(\"a\")\n    } else if not b {\n        text(\"b\")\n    } else {\n        text(\"c\")\n    }\n    text(if b { \"x\" } else { \"y\" })\n}";
        assert!(codes(src).is_empty(), "{:?}", codes(src));
        assert_eq!(
            codes("fn f(b: Bool) -> Int {\n    return if b then 1 else 2\n}"),
            vec!["E003"],
            "`if ... then ... else` is gone"
        );
        assert_eq!(
            codes("fn f(b: Bool) -> Int {\n    if b { 1 } else { \"x\" }\n}"),
            vec!["E020"]
        );
    }

    phase actions_invoke_by_calling_and_try_gives_a_result;
    // An action calls another by naming it, and `try` gives the call's `Result`.
    {
        let src = "type L {\n    n: Int merge counter\n}\naction bump(l: L) {\n    l.n += 1\n}\naction size(l: L) -> Int {\n    l.n\n}\naction f(l: L) -> Text {\n    bump(l)\n    let r: Result<(), Text> = try bump(l)\n    let s: Result<Int, Text> = try size(l)\n    match s {\n        .ok(v) => \"{v}\",\n        .err(why) => match r {\n            .ok => why,\n            .err(e) => e,\n        },\n    }\n}";
        assert!(codes(src).is_empty(), "{:?}", codes(src));
        assert_eq!(
            codes("type L {\n    n: Int\n}\naction a(l: L) {\n}\naction f(l: L) {\n    do a(l)\n}"),
            vec!["E003"]
        );
    }

    phase anchors_are_written_with_as;
    // USER REQUIREMENT (2026-10-20): "Anchors: `button(...) as plus` instead of postfix `#plus`."
    {
        let c = crate::common::compile_body(
            "type C {\n    n: Int merge counter\n}\naction inc(c: C) {\n    c.n += 1\n}\nview v(c: C) {\n    button(\"+1\", on: inc(c)) as plus\n}",
        );
        assert_eq!(c.meta.views[0].anchors[0].name, "plus");
        assert_eq!(
            codes("type C {\n    n: Int\n}\nview v(c: C) {\n    text(\"x\") #plus\n}"),
            vec!["E003"]
        );
    }
}

const SHAPES: &str = "enum Shape {\n    dot\n    line\n    box\n}\n";

tilo_test_env::scenario! {
    /// Roots, default views, view state, a package's messages and a view's answer to a request.
    fn roots_view_state_and_messages_reach_the_metadata;

    phase roots_and_default_views_are_in_the_metadata;
    // USER REQUIREMENT (2026-10-20): package-level `root T` and `default view v for T`
    // (workspace-model.md, "Apps") "in the compiler and metadata".
    {
        let c = crate::common::compile_body(
            "type Book {\n    title: Text\n}\ntype Shelf {\n    books: Collection<Book>\n}\nroot Shelf\ndefault view shelf for Shelf\ndefault view book for Book\nview shelf(s: Shelf) {\n    std.page(s) {\n        for b in s.books {\n            button(b.title, on: open(b))\n        }\n    }\n}\nview book(b: Book) {\n    std.document(b) {\n        text(b.title)\n    }\n}\nview cover(b: Book) {\n    button(b.title, on: open(b, view: book))\n}",
        );
        let id = |name: &str| c.ids.get(name).expect("an id").to_string();
        assert_eq!(c.meta.roots, vec![id("Shelf")]);
        assert_eq!(
            c.meta.default_view(&id("Shelf")),
            Some(id("shelf").as_str())
        );
        assert_eq!(c.meta.default_view(&id("Book")), Some(id("book").as_str()));
    }

    phase view_state_is_declared_read_bound_and_set;
    // USER REQUIREMENT (2026-10-20): view state per workspace-model.md: "inside a view body,
    // `state name: T = default` (per person per window) declarations, readable in the view;
    // changed only via bindings (`bind: name`) or a platform action reference
    // `set(name, value)` usable in `on:`."
    {
        let c = crate::common::compile_body(
            "enum Order {\n    recent\n    title\n}\nview v() {\n    state order: Order = .recent\n    state query: Text\n    state open: Bool = false\n    stack {\n        input(bind: query, placeholder: \"Query\")\n        checkbox(\"Open\", bind: open)\n        button(\"By title\", on: set(order, .title))\n        if order == .title {\n            text(query)\n        }\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let state = &c.meta.views[0].state;
        let names: Vec<&str> = state.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["order", "query", "open"]);
        assert_eq!(state[0].ty, "enum Order");
        assert_eq!(
            codes(
                "view v() {\n    state n: Int = 0\n    text(\"{n}\")\n}\nfn f() -> Int {\n    return n\n}"
            ),
            vec!["E014"],
            "view state is the view's own"
        );
    }

    phase a_templates_text_parameter_carries_its_callers_message;
    // A template's text parameter is words the view shows, as a component's prop of words is: the literal a
    // caller gives it is the caller's message.
    {
        let c = compile(
            "type Talk {\n    topic: Text\n}\nroot Talk\ndefault view talk for Talk\nview talk(t: Talk) {\n    state draft: RichText = RichText(\"\")\n    std.composer(draft, \"Say something about {t.topic}\", set(draft, RichText(\"\")))\n}",
        );
        crate::common::validate(&c.wasm);
        let source = tilolang::messages::source_catalogue(&c.meta);
        assert!(
            source.contains(".w-say-something-about = Say something about"),
            "the caller's sentence is its message: {source}"
        );
    }

    phase an_icon_a_template_is_given_is_no_message;
    // `icon: "package"` names a glyph, the same in every language: the words beside it are the
    // caller's message, the icon's name is not.
    {
        let c = compile(
            "type Talk {\n    topic: Text\n}\nroot Talk\ndefault view talk for Talk\nview talk(t: Talk) {\n    state chosen: Text\n    std.places(chosen, [], \"Every topic\", icon: \"package\")\n}",
        );
        crate::common::validate(&c.wasm);
        let source = tilolang::messages::source_catalogue(&c.meta);
        assert!(source.contains(".w-every-topic = Every topic"), "{source}");
        assert!(!source.contains("= package"), "an icon's name is no message: {source}");
    }

    phase an_icon_a_view_is_given_is_no_message;
    // The same for a view of the app's own that hands its `icon` on: the glyph's name is no message,
    // the label beside it is.
    {
        let c = compile(
            "type Talk {\n    topic: Text\n}\nroot Talk\ndefault view talk for Talk\nview talk(t: Talk) {\n    mark(\"Pinned talk\", icon: \"pin\")\n}\nview mark(label: Text, icon: Option<Text>) {\n    state chosen: Text\n    std.places(chosen, [], label, icon: icon)\n}",
        );
        crate::common::validate(&c.wasm);
        let source = tilolang::messages::source_catalogue(&c.meta);
        assert!(source.contains(".w-pinned-talk = Pinned talk"), "{source}");
        assert!(!source.contains("= pin\n"), "an icon's name is no message: {source}");
    }

    phase a_plain_buttons_label_is_a_message;
    // A button with words of its own (`button("Take one off", on: ...)`) shows them as the button's
    // label, so they are the view's message like any other words it shows, positional or named.
    {
        let c = compile(
            "type Shelf {\n    books: Int merge counter\n}\nroot Shelf\ndefault view shelf for Shelf\naction add_book(s: Shelf) {\n    s.books += 1\n}\nview shelf(s: Shelf) {\n    state open: Bool = false\n    stack {\n        button(\"Show more\", on: set(open, true))\n        button(label: \"Add a book\", description: \"One more on the shelf\", on: add_book(s))\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let source = tilolang::messages::source_catalogue(&c.meta);
        for line in [
            "    .w-show-more = Show more",
            "    .w-add-a-book = Add a book",
            "    .w-one-more-on-the-shelf = One more on the shelf",
        ] {
            assert!(source.contains(line), "{line:?} in {source}");
        }
    }

    phase an_actions_label_its_reasons_and_what_it_says_are_messages;
    // Every word a person reads is a message: an action's label that follows its target, why it cannot run,
    // and the words its body writes with `say` into a record.
    {
        let c = compile(
            "type Note {\n    title: Text\n    pinned: Bool\n}\ntype Book {\n    notes: Collection<Note>\n}\nroot Book\ndefault view book for Book\naction pin(n: Note, pinned: Bool = not n.pinned) (\n    label: if pinned { \"Pin\" } else { \"Unpin\" },\n) {\n    require n.title != \"\" \"Name the note first\"\n    n.pinned = pinned\n}\naction tally(b: Book) {\n    let n = b.notes.count(x -> x.pinned)\n    b.notes.insert(Note(title: std.say(\"{n} pinned\")))\n}\nview book(b: Book) {\n    for n in b.notes {\n        button(pin(n))\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let source = tilolang::messages::source_catalogue(&c.meta);
        let pin = tilolang::messages::key_of(c.ids.get("pin@Note").expect("the action"));
        let tally = tilolang::messages::key_of(c.ids.get("tally@Book").expect("the action"));
        for line in [
            format!("{pin} = Pin"),
            "    .w-pin = Pin".to_owned(),
            "    .w-unpin = Unpin".to_owned(),
            "    .w-name-the-note-first = Name the note first".to_owned(),
            format!("{tally} = Tally"),
            "    .w-pinned = { $n } pinned".to_owned(),
        ] {
            assert!(source.contains(&line), "{line:?} in {source}");
        }
        assert_eq!(
            codes("action a() {\n    let t = \"x\"\n    let s = std.say(t)\n}"),
            vec!["E022"],
            "`std.say` takes the words themselves"
        );
    }

    phase an_apps_own_say_action_and_the_words_marker_stand_side_by_side;
    // An app's own `say` action keeps its name: the words marker is the library's `std.say`, so the bare name
    // is the package's to declare.
    {
        let c = compile(
            "type Line {\n    said: Text\n}\n\ntype Talk {\n    lines: Collection<Line>\n}\n\nroot Talk\n\ndefault view talk for Talk\n\n/// Posts a line.\naction say(t: Talk, said: Text) {\n    t.lines.insert(Line(said: said))\n}\n\n/// Posts a line that says how many came before it.\naction greet(t: Talk) {\n    let n = t.lines.count()\n    say(t, std.say(\"{n} lines before this\"))\n}\n\nview talk(t: Talk) {\n    for l in t.lines {\n        text(l.said)\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let say = tilolang::messages::key_of(c.ids.get("say@Talk").expect("the app's own action"));
        let greet = tilolang::messages::key_of(c.ids.get("greet@Talk").expect("the action"));
        let source = tilolang::messages::source_catalogue(&c.meta);
        for line in [
            format!("{say} = Say"),
            "    .doc = Posts a line.".to_owned(),
            format!("{greet} = Greet"),
            "    .w-lines-before-this = { $n } lines before this".to_owned(),
        ] {
            assert!(source.contains(&line), "{line:?} in {source}");
        }
        // With no action of its own named `say`, the marker is still `std.say`: a bare `say` names
        // nothing, and the error says which call marks words.
        assert_eq!(
            codes("action a() {\n    let s = say(\"x\")\n}"),
            vec!["E014"],
            "the words marker is `std.say`"
        );
    }

    phase a_parameters_label_is_what_a_person_reads_and_its_name_records_the_argument;
    // What a parameter is called where a person gives it is the message its key holds: its `label:` when its
    // name in words would read as something else beside the value.
    {
        let c = compile(
            "type Video {\n    title: Text\n    watch_later: Bool\n}\ntype Tube {\n    videos: Collection<Video>\n}\nroot Tube\ndefault view tube for Tube\n/// Keeps the video to watch later, or takes it off the list.\naction watch_later(v: Video, saved: Bool (label: \"On the Watch later list\") = not v.watch_later, at: Int = 0) {\n    v.watch_later = saved\n}\nview tube(t: Tube) {\n    for v in t.videos {\n        button(watch_later(v))\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let action = tilolang::messages::key_of(c.ids.get("watch_later@Video").expect("the action"));
        let source = tilolang::messages::source_catalogue(&c.meta);
        assert!(
            source.contains(&format!("{action}-saved = On the Watch later list")),
            "the label is the words a person reads: {source}"
        );
        assert!(
            source.contains(&format!("{action}-at = At")),
            "a parameter nothing labels reads its name in words: {source}"
        );
        let params = &c
            .meta
            .actions
            .iter()
            .find(|a| a.name == "watch_later")
            .expect("the action")
            .params;
        assert_eq!(params[1].name, "saved", "the argument keeps its name");
        assert_eq!(params[1].words(), "On the Watch later list");
        assert_eq!(params[2].words(), "At");
    }

    phase view_state_of_a_component_called_in_a_lists_row_is_the_rows;
    // A list's rows are a view of their own (`<view>~row<n>`), and a component called in a row that declares
    // `state` keeps it there.
    {
        let c = compile(
            "type Note {\n    title: Text\n}\ntype Book {\n    notes: Collection<Note>\n}\nroot Book\ndefault view book for Book\naction add(b: Book, title: Text) {\n    b.notes.insert(Note(title: title))\n}\nview book(b: Book) {\n    stack {\n        for n in b.notes {\n            text(n.title)\n            std.add_entry(\"New note\", add(b, \"\"))\n        }\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let view = c.ids.get("book").expect("the view");
        let row = c
            .meta
            .views
            .iter()
            .find(|v| v.id == format!("{view}~row0"))
            .unwrap_or_else(|| panic!("the row of the notes list: {:?}", c.meta.views));
        let ids: Vec<&str> = row.state.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec![format!("{}:add_entry.typed", row.id)]);
        assert_eq!(row.state[0].name, "typed");
    }

    phase a_loop_rows_words_are_a_message_of_the_view_it_stands_in;
    // A row is compiled as a view of its own (`<view>~row<n>`), which has no message: the words it shows
    // are attributes of the view whose body the loop is in, or a person could not translate them.
    {
        let c = compile(
            "type Item {\n    name: Text\n}\ntype Shelf {\n    items: List<Item>\n}\nroot Shelf\ndefault view shelf for Shelf\nview shelf(s: Shelf) {\n    stack {\n        for i in s.items {\n            text(\"A row of the shelf\")\n            ui.Button(\"Press the row\") { }\n        }\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let view = c.ids.get("shelf").expect("the view");
        let source = tilolang::messages::source_catalogue(&c.meta);
        let heading = format!("{} = Shelf", tilolang::messages::key_of(view));
        assert!(source.contains(&heading), "{heading:?} in {source}");
        for line in [
            "    .w-a-row-of-the-shelf = A row of the shelf".to_owned(),
            "    .w-press-the-row = Press the row".to_owned(),
        ] {
            assert!(source.contains(&line), "{line:?} in {source}");
        }
        let under = source
            .find(".w-a-row-of-the-shelf")
            .expect("the row's words");
        assert!(
            under > source.find(&heading).expect("the view's message"),
            "the row's words are the view's attributes: {source}"
        );
    }

    phase a_helper_fns_words_are_messages_of_its_own_declaration;
    // A `fn` that hands words back is part of what a view shows: the literals its body returns are
    // messages, under the fn's own declaration, so a window reading another language translates the
    // sentence a row is built from and not only the sentence a view writes directly.
    {
        let c = compile(
            "type Answer {\n    name: Text\n    allowed: Bool\n}\ntype Book {\n    answers: List<Answer>\n}\nroot Book\ndefault view book for Book\nfn standing(a: Answer) -> Text {\n    if a.allowed { \"Allowed\" } else { \"Refused\" }\n}\nfn words(a: Answer) -> Text {\n    if a.allowed { \"Yes for {a.name}\" } else { \"No, {a.name}: {standing(a)}\" }\n}\nview book(b: Book) {\n    for a in b.answers {\n        text(words(a))\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let source = tilolang::messages::source_catalogue(&c.meta);
        let words = tilolang::messages::key_of(c.ids.get("words").expect("the fn"));
        let standing = tilolang::messages::key_of(c.ids.get("standing").expect("the fn"));
        for line in [
            format!("{words} = Words"),
            "    .w-yes-for = Yes for { $name }".to_owned(),
            "    .w-no = No, { $name }: { $standing }".to_owned(),
            format!("{standing} = Standing"),
            "    .w-allowed = Allowed".to_owned(),
            "    .w-refused = Refused".to_owned(),
        ] {
            assert!(source.contains(&line), "{line:?} in {source}");
        }
    }

    phase a_helper_fns_words_are_no_message_where_no_view_shows_them;
    // A fn no view shows hands back data: its literal is a tag, a query or a key, and stays text.
    {
        let c = compile(
            "type Note {\n    tag: Text\n}\ntype Book {\n    notes: List<Note>\n}\nroot Book\ndefault view book for Book\nfn tag_of(n: Note) -> Text {\n    \"private\"\n}\nview book(b: Book) {\n    for n in b.notes {\n        text(n.tag)\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let source = tilolang::messages::source_catalogue(&c.meta);
        let tag = tilolang::messages::key_of(c.ids.get("tag_of").expect("the fn"));
        assert!(
            !source.contains(&format!("{tag}.w-private")),
            "a fn no view shows writes no message: {source}"
        );
    }

    phase a_lets_value_that_names_its_own_binding_is_followed_once;
    // `let label = if let label = ... { label }` binds the name its value uses: following the value
    // as what a view shows would follow it to itself, forever. The words inside it are still the
    // ones the view shows, and the package compiles.
    {
        let c = compile(
            "type Answer {\n    name: Text\n    label: Option<Text>\n}\ntype Book {\n    answers: List<Answer>\n}\nroot Book\ndefault view book for Book\nfn words(a: Answer) -> Text {\n    let label = if let label = a.label { label } else { \"unlabelled\" }\n    \"{a.name}: {label}\"\n}\nview book(b: Book) {\n    for a in b.answers {\n        text(words(a))\n    }\n}",
        );
        crate::common::validate(&c.wasm);
        let source = tilolang::messages::source_catalogue(&c.meta);
        let words = tilolang::messages::key_of(c.ids.get("words").expect("the fn"));
        assert!(source.contains(&format!("{words} = Words")), "{source}");
        assert!(
            source.contains(".w-unlabelled = unlabelled"),
            "the branch a `let` keeps is words the view shows: {source}"
        );
    }

    phase a_view_answers_a_request_to_show_an_item_of_a_type_it_lists;
    // A view answers a request to show an item of a type it lists (`on show(x: T): ...`): the action it makes
    // in its own state, run with the item.
    {
        let c = compile(
            "type Note {\n    title: Text\n}\nview v(n: Note) {\n    state opened: Option<Note> = .none\n    \
         on show(x: Note): set(opened, x)\n    text(\"the list\")\n}",
        );
        crate::common::validate(&c.wasm);
        let [show] = c.meta.views[0].shows.as_slice() else {
            panic!("the view answers `on show` once: {:?}", c.meta.views[0].shows);
        };
        assert_eq!(show.ty, c.meta.types[0].id);
        assert_eq!(show.func.params.len(), 1, "it is given the item alone");
        assert_eq!(show.func.params[0].name, "x");
        // A type that is no item of the app's, and a show that names none: both are refused.
        let int = "type Note {\n    title: Text\n}\naction ping(n: Note) {\n    n.title = \"p\"\n}\n\
               view v(n: Note) {\n    on show(x: Int): ping(n)\n    text(\"the list\")\n}";
        assert_eq!(codes(int), vec!["E063"]);
        let unnamed = "type Note {\n    title: Text\n}\naction ping(n: Note) {\n    n.title = \"p\"\n}\n\
                    view v(n: Note) {\n    on show: ping(n)\n    text(\"the list\")\n}";
        assert_eq!(codes(unnamed), vec!["E063"]);
        // The view's state is the live view's to start: a default that reads the view's own parameter is no part
        // of the frame that answers with the item.
        let held = compile(
            "type Note {\n    title: Text\n}\ntype Book {\n    notes: Collection<Note>\n}\n\
         root Book\ndefault view book for Book\n\
         view book(b: Book) {\n    state opened: Option<Note> = b.notes.first()\n    \
         on show(x: Note): set(opened, x)\n    text(\"the list\")\n}",
        );
        crate::common::validate(&held.wasm);
    }

    phase a_view_names_the_places_its_window_opens_at;
    // `on show week: ...` names a place a caller opens the window at: the action it makes in the view's own
    // state, run over the view's own parameters, called by its name or by the words written for it,
    // which its catalogue carries under the place's id.
    {
        let source = "type Book {\n    title: Text\n}\nroot Book\ndefault view book for Book\n\
                      view book(b: Book) {\n    state place: Text = \"month\"\n    \
                      on show week: set(place, \"week\")\n    \
                      on show inbox \"Task inbox\": set(place, \"tasks\")\n    \
                      text(place)\n}\n";
        let c = compile(source);
        crate::common::validate(&c.wasm);
        let places = &c.meta.views[0].places;
        let named: Vec<(&str, &str)> = places
            .iter()
            .map(|place| (place.name.as_str(), place.label.as_str()))
            .collect();
        assert_eq!(named, [("week", "Week"), ("inbox", "Task inbox")]);
        let given: Vec<Vec<&str>> = places
            .iter()
            .map(|place| place.func.params.iter().map(|p| p.name.as_str()).collect())
            .collect();
        assert_eq!(given, [["b"], ["b"]], "run over what the window shows");
        assert_eq!(
            places[0].id,
            c.ids.get("book.show.week").expect("the place's id").to_owned()
        );
        assert_eq!(
            c.meta.places_of(&c.meta.types[0].id).len(),
            2,
            "the places of a window of the type"
        );
        let catalogue = tilolang::messages::source_catalogue(&c.meta);
        let inbox = tilolang::messages::key_of(&places[1].id);
        assert!(catalogue.contains(&format!("\n{inbox} = Task inbox\n")), "{catalogue}");
        // The canonical form writes it as it was written.
        let printed = tilolang::print::print_module(
            &tilolang::parse(&format!("app t.x \"X\"\n{source}")).expect("it parses"),
        );
        assert!(printed.contains("on show inbox \"Task inbox\": set(place, \"tasks\")"), "{printed}");
        // A place declared twice, and one whose handler makes no action, are refused.
        let twice = "type Book {\n    title: Text\n}\nview v(b: Book) {\n    state place: Text = \"\"\n    \
                     on show week: set(place, \"week\")\n    on show week: set(place, \"w\")\n    \
                     text(place)\n}";
        assert_eq!(codes(twice), vec!["E011"]);
        let not_an_action = "type Book {\n    title: Text\n}\nview v(b: Book) {\n    \
                             on show week: 3\n    text(\"x\")\n}";
        assert!(!codes(not_an_action).is_empty());
    }
}
