//! Outcomes and deltas (convergence design 1.1): action parameter defaults, evaluated when the
//! action is invoked without the argument, and the register writes the compiler refuses.

use crate::common::{compile, validate};

const TODO: &str = "type Todo {\n    title: Text\n    done: Bool = false\n}\n";

fn body(rest: &str) -> String {
    format!("app t.x \"X\"\n{TODO}{rest}\n")
}

const CHECK: &str = "/// Checks or unchecks an item.\naction check(item: Todo, done: Bool = not item.done) (label: if done { \"Check\" } else { \"Uncheck\" }, icon: .check, on: item.done) {\n    item.done = done\n}\n";

fn diagnostics(src: &str) -> Vec<tilolang::Diagnostic> {
    crate::common::compile_with(src, &[])
        .err()
        .unwrap_or_default()
}

tilo_test_env::scenario! {
    /// Action parameter defaults.
    fn an_actions_parameter_default_is_evaluated_when_the_argument_is_left_out;

    phase a_default_is_parsed_printed_and_described_in_the_metadata;
    {
        let src = body(CHECK);
        let c = compile(&src);
        let check = c
            .meta
            .actions
            .iter()
            .find(|a| a.name == "check")
            .expect("the action");
        assert_eq!(check.params.len(), 2);
        assert!(check.params[0].default.is_none(), "the target has none");
        let done = check.params[1]
            .default
            .as_ref()
            .expect("`done` has a default");
        assert_eq!(done.text, "not item.done");
        assert_eq!(done.export, format!("d_{}_done", check.id));
        let exported = c
            .wasm
            .windows(done.export.len())
            .any(|w| w == done.export.as_bytes());
        assert!(exported, "the module exports the default's function");
        validate(&c.wasm);
        let printed = tilolang::print_module(&tilolang::parse(&src).expect("parses"));
        assert!(
            printed.contains("action check(item: Todo, done: Bool = not item.done) ("),
            "{printed}"
        );
    }

    phase the_static_label_is_what_a_target_at_rest_is_offered;
    {
        let c = compile(&body(CHECK));
        let check = c
            .meta
            .actions
            .iter()
            .find(|a| a.name == "check")
            .expect("the action");
        assert_eq!(
            check.label, "Check",
            "an item at rest is not done, so `done` defaults to true"
        );
        assert!(check.present.is_some(), "the label follows the item");
    }

    phase a_default_reads_only_the_parameters_before_it;
    {
        let later =
            body("action a(item: Todo, flag: Bool = later, later: Bool) {\n    item.done = flag\n}");
        assert_eq!(codes_of(&later), vec!["E028"]);
        let itself = body("action a(item: Todo, flag: Bool = not flag) {\n    item.done = flag\n}");
        let d = diagnostics(&itself);
        assert_eq!(
            d.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(),
            vec!["E028"]
        );
        assert!(d[0].message.contains("reads itself"), "{}", d[0].message);
        let earlier = body(
            "action a(item: Todo, title: Text = item.title, again: Text = title) {\n    item.title = again\n}",
        );
        assert!(
            codes_of(&earlier).is_empty(),
            "an earlier parameter and its default are in scope"
        );
    }

    phase a_default_is_pure;
    {
        let acts = body(&format!(
            "{CHECK}action a(item: Todo, x: Int = check(item)) {{\n    item.done = true\n}}"
        ));
        assert!(
            codes_of(&acts).contains(&"E043".to_owned()),
            "{:?}",
            codes_of(&acts)
        );
        let time = body("action a(item: Todo, at: Time = now) {\n    item.done = true\n}");
        assert_eq!(codes_of(&time), vec!["E049"]);
    }

    phase a_default_is_an_actions_parameter_or_a_component_views_option;
    {
        // A view whose parameter takes a default is a component, and a call that leaves the option
        // out gets it. A `fn`'s parameters take none.
        let component = body("view v(item: Todo, x: Int = 1) {\n    text(item.title)\n}");
        assert!(
            codes_of(&component).is_empty(),
            "{:?}",
            codes_of(&component)
        );
        let func = body("fn f(x: Int = 1) -> Int {\n    x\n}");
        assert_eq!(codes_of(&func), vec!["E028"], "{func}");
    }

    phase a_call_may_leave_out_a_defaulted_argument;
    {
        let views = body(&format!(
            "{CHECK}view v(item: Todo) {{\n    button(check(item))\n    button(check(item, done: false))\n}}"
        ));
        assert!(codes_of(&views).is_empty(), "{:?}", codes_of(&views));
        let actions = body(&format!(
            "{CHECK}action again(item: Todo) {{\n    check(item)\n    check(item, false)\n}}"
        ));
        assert!(codes_of(&actions).is_empty(), "{:?}", codes_of(&actions));
        validate(&compile(&actions).wasm);
        // A control may leave out what a form can ask for: pressing it opens the action's form.
        let asked = body(&format!(
            "{CHECK}view v(item: Todo) {{\n    button(check())\n}}"
        ));
        assert!(codes_of(&asked).is_empty(), "{:?}", codes_of(&asked));
        // A call that runs at once has nobody to ask: a parameter without a default is required.
        let missing = body(&format!(
            "{CHECK}action again(item: Todo) {{\n    check()\n}}"
        ));
        assert_eq!(
            codes_of(&missing),
            vec!["E022"],
            "a parameter without a default is required"
        );
    }

    phase a_call_may_leave_out_a_parameter_before_one_it_gives;
    {
        let decl = "action change(item: Todo, done: Bool = not item.done, title: Text = item.title) {\n    item.done = done\n    item.title = title\n}\n";
        let applied = body(&format!(
            "{decl}view v(item: Todo) {{\n    button(change(item, title: \"x\"))\n}}"
        ));
        assert!(codes_of(&applied).is_empty(), "{:?}", codes_of(&applied));
        validate(&compile(&applied).wasm);
        // A call of another action leaves them out the same way: `done` is the item's then.
        let called = body(&format!(
            "{decl}action a(item: Todo) {{\n    change(item, title: \"x\")\n}}"
        ));
        assert!(codes_of(&called).is_empty(), "{:?}", codes_of(&called));
        validate(&compile(&called).wasm);
    }

    phase a_call_leaves_out_a_defaulted_bool_by_name;
    {
        let decl = "action file(item: Todo, done: Bool = false, title: Text) {\n    item.done = done\n    item.title = title\n}\n";
        let applied = body(&format!(
            "{decl}view v(item: Todo) {{\n    button(file(item, title: \"x\"))\n}}"
        ));
        assert!(codes_of(&applied).is_empty(), "{:?}", codes_of(&applied));
        validate(&compile(&applied).wasm);
        // A parameter with no default still cannot be passed over: its value is nobody's default.
        let given = body(
            "action file(item: Todo, title: Text, done: Bool = false) {\n    item.done = done\n    item.title = title\n}\naction f(item: Todo) {\n    file(item, done: true)\n}",
        );
        assert_eq!(codes_of(&given), vec!["E022"], "{:?}", codes_of(&given));
    }

    phase a_label_reads_a_defaulted_parameter_but_not_one_without_a_default;
    {
        assert!(codes_of(&body(CHECK)).is_empty());
        let given = body(
            "action retitle(item: Todo, title: Text) (label: if title == \"\" { \"Clear\" } else { \"Rename\" }) {\n    item.title = title\n}",
        );
        assert_eq!(codes_of(&given), vec!["E090"]);
    }

    phase a_requirement_may_read_a_given_argument_and_is_checked_when_the_action_runs;
    // A requirement on an argument the caller gives cannot be decided where the action is offered,
    // before it is given: it never hides the action, and is checked when the action runs with it.
    {
        let src = body(
            "action retitle(item: Todo, title: Text) (label: \"Rename…\") {\n    require not item.done \"It is done\"\n    require title != item.title \"It has that title already\"\n    item.title = title\n}",
        );
        assert!(codes_of(&src).is_empty(), "{:#?}", diagnostics(&src));
    }

    phase a_parameter_with_a_default_is_left_out_wherever_it_stands;
    {
        // `.none` is a constant: it needs no parameter before it, nor code to compute it, so an app
        // published without a module can leave it out too.
        let decl = "action file(item: Todo, under: Option<Text> = .none, title: Text) {\n    item.title = title\n}\n";
        for applied in [
            "view v(item: Todo) {\n    button(file(item, title: \"x\"))\n}",
            "action f(item: Todo) {\n    file(item, title: \"x\")\n}",
        ] {
            let src = body(&format!("{decl}{applied}"));
            assert!(codes_of(&src).is_empty(), "{applied}: {:?}", codes_of(&src));
            validate(&compile(&src).wasm);
        }
        // A default that is computed is the item's too: it is worked out when the action runs.
        let computed = body(
            "action change(item: Todo, done: Bool = not item.done, title: Text) {\n    item.done = done\n    item.title = title\n}\naction f(item: Todo) {\n    change(item, title: \"x\")\n}",
        );
        assert!(codes_of(&computed).is_empty(), "{:?}", codes_of(&computed));
        validate(&compile(&computed).wasm);
    }
}

tilo_test_env::scenario! {
    /// The register writes the compiler refuses.
    fn a_register_written_from_itself_is_refused;

    phase a_register_written_from_itself_is_refused_with_both_fixes;
    // A register written from itself means "recompute where it is applied": two people ticking the
    // same item at once cancel out. The error names both ways to say what was meant.
    {
        let d = diagnostics(&body(
            "action toggle(item: Todo) {\n    item.done = not item.done\n}",
        ));
        assert_eq!(d.len(), 1, "{d:#?}");
        assert_eq!(d[0].code, "E039");
        let m = &d[0].message;
        assert!(m.contains("item.done = not item.done"), "{m}");
        assert!(
            m.contains("done: Bool = not item.done"),
            "names the outcome fix: {m}"
        );
        assert!(m.contains("merge counter"), "names the delta fix: {m}");
        let n = "type C {\n    n: Int\n    f: Float\n    m: Int\n}\n";
        for write in [
            "c.n = c.n + 1",
            "c.n = c.n - 2",
            "c.n = 3 + c.n",
            "c.f = c.f - 0.5",
        ] {
            let d = diagnostics(&format!(
                "app t.x \"X\"\n{n}action a(c: C) {{\n    {write}\n}}\n"
            ));
            assert_eq!(
                d.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(),
                vec!["E039"],
                "{write}"
            );
            assert!(
                d[0].message.contains("merge counter") && d[0].message.contains("default"),
                "{}",
                d[0].message
            );
        }
    }

    phase the_check_follows_the_value_through_lets;
    {
        for b in [
            "let flipped = not item.done\n    item.done = flipped",
            "let was = item.done\n    item.done = not was",
            "let it = item\n    it.done = not item.done",
            "let it = item\n    let was = it.done\n    item.done = not was",
        ] {
            let src = body(&format!("action a(item: Todo) {{\n    {b}\n}}"));
            assert_eq!(codes_of(&src), vec!["E039"], "{b}");
        }
        let looped = "type L {\n    items: Collection<Todo>\n}\naction all(l: L) {\n    for item in l.items {\n        item.done = not item.done\n    }\n}";
        assert_eq!(codes_of(&body(looped)), vec!["E039"]);
    }

    phase other_computations_from_a_register_are_legitimate_replays;
    {
        let fine = [
            "fn tidy(t: Text) -> Text {\n    t\n}\ntype T {\n    tag: Text merge register\n    n: Int\n    m: Int\n    c: Int merge counter\n}\naction a(t: T) {\n    t.tag = tidy(t.tag)\n    t.n = t.n * 2\n    t.n = t.m + 1\n    t.c += 1\n}",
            "action a(item: Todo, other: Todo) {\n    item.done = not other.done\n}",
            "action a(item: Todo, done: Bool = not item.done) {\n    item.done = done\n}",
            "action a(item: Todo) {\n    let d = not item.done\n    d = true\n    item.done = d\n}",
            "action a(item: Todo) {\n    item.done = item.done\n}",
        ];
        for src in fine {
            assert!(
                codes_of(&body(src)).is_empty(),
                "{src}: {:?}",
                codes_of(&body(src))
            );
        }
    }
}

fn codes_of(src: &str) -> Vec<String> {
    diagnostics(src).into_iter().map(|d| d.code).collect()
}

/// An action of a package published without a module (a native app's, the session's), as the
/// platform reads its surface: a parameter the app may go without is `Option<T> = .none`.
fn published() -> tilolang::PackageMeta {
    use tilolang::meta::{ActionMeta, DefaultMeta, ParamMeta};
    let param = |name: &str, ty: &str, optional: bool| ParamMeta {
        name: name.to_owned(),
        ty: if optional {
            format!("Option<{ty}>")
        } else {
            ty.to_owned()
        },
        default: optional.then(DefaultMeta::none),
        place: false,
        entry: false,
        label: None,
        secret: false,
    };
    tilolang::PackageMeta {
        app: "so.tilo.session".to_owned(),
        title: "Session".to_owned(),
        actions: vec![ActionMeta {
            id: "place".to_owned(),
            name: "place".to_owned(),
            verb: String::new(),
            doc: String::new(),
            params: vec![
                param("workspace", "Text", true),
                param("row", "Int", true),
                param("resource", "tilo.host.Resource", false),
                param("x", "Int", true),
                param("y", "Int", true),
                param("width", "Int", true),
            ],
            result: None,
            class: tilolang::types::EffectClass::Undoable,
            leaves: false,
            reaches: Vec::new(),
            label: String::new(),
            icon: None,
            role: None,
            scenario: false,
            did: None,
            did_many: None,
            did_by: None,
            keywords: Vec::new(),
            search: None,
            uses: Vec::new(),
            applies: false,
            present: None,
            toggles: None,
            settles: None,
            field: None,
            key: None,
            group: None,
            export: None,
            guard: false,
            invokes: false,
            calls_by_address: false,
            outside: Vec::new(),
            notice: false,
            waits: false,
            opens: Vec::new(),
            shows: Vec::new(),
            takes: Vec::new(),
        }],
        ..tilolang::PackageMeta::default()
    }
}

tilo_test_env::scenario! {
    /// Names and actions imported from a package published without a module.
    fn an_imported_action_is_named_and_keeps_its_optional_parameters;

    phase an_imported_name_read_as_a_value_says_what_to_write;
    {
        let session = published();
        let said = |decl: &str| -> Vec<(String, String)> {
            let src = format!("app t.x \"X\"\nuse so.tilo.session as session\n{TODO}{decl}\n");
            crate::common::compile_with(&src, std::slice::from_ref(&session))
                .err()
                .unwrap_or_default()
                .into_iter()
                .map(|d| (d.code, d.message))
                .collect()
        };
        let action = said("action f(item: Todo) {\n    let a = session.place\n}");
        assert!(
            matches!(action.as_slice(), [(code, message)] if code == "E026"
                && message.contains("call it: `session.place(workspace: Option<Text> = .none")
                && message.contains("resource: tilo.host.Resource")),
            "{action:?}"
        );
        let unknown = said("action f(item: Todo) {\n    let a = session.plac\n}");
        assert!(
            matches!(unknown.as_slice(), [(code, message)] if code == "E014"
                && message.contains("did you mean `session.place`?")),
            "{unknown:?}"
        );
    }

    phase an_imported_action_keeps_its_optional_parameters;
    {
        let session = published();
        let codes = |decl: &str| -> Vec<String> {
            let src = format!("app t.x \"X\"\nuse so.tilo.session as session\n{TODO}{decl}\n");
            match crate::common::compile_with(&src, std::slice::from_ref(&session)) {
                Ok(compiled) => {
                    validate(&compiled.wasm);
                    Vec::new()
                }
                Err(d) => d.into_iter().map(|d| d.code).collect(),
            }
        };
        // The optional ones are left out, before and after the one given; a value for an
        // `Option<Int>` is written as the Int, and a resource is passed as the value it is.
        assert_eq!(
            codes("action f(item: Todo) {\n    session.place(resource: item, x: 80, y: 60)\n}"),
            Vec::<String>::new()
        );
        assert_eq!(
            codes("action f(item: Todo) {\n    session.place(resource: item)\n}"),
            Vec::<String>::new()
        );
        // What the app needs is still required, and a resource is no text.
        assert_eq!(
            codes("action f(item: Todo) {\n    session.place(x: 80)\n}"),
            vec!["E022"]
        );
        assert_eq!(
            codes("action f(item: Todo) {\n    session.place(resource: \"tl:x:1\")\n}"),
            vec!["E020"]
        );
    }
}
