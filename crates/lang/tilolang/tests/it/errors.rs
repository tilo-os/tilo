//! One test per error code, plus the shape of diagnostics.

use crate::common::{codes, codes_with, compile, compile_with, todo_meta};
use tilolang::IdsLock;

const C: &str = "type C {\n    n: Int merge counter\n    r: Int\n    t: Text\n    o: Option<Int>\n    items: Collection<C>\n    s: Set<Text>\n}\n";

fn with_c(rest: &str) -> String {
    format!("{C}{rest}")
}

fn expect(code: &str, body: &str) {
    let got = codes(body);
    assert!(
        got.iter().any(|c| c == code),
        "expected {code} for:\n{body}\ngot {got:?}"
    );
}

fn with_todo(body: &str) -> Vec<String> {
    codes_with(body, &[todo_meta()])
}

tilo_test_env::scenario! {
    /// E001 to E005: what the lexer and the parser refuse.
    fn lexing_and_syntax_errors_e001_to_e005;

    phase e003_syntax_error;
    {
        expect("E003", "type {");
    }

    phase e003_flow_is_not_a_declaration;
    {
        let err = crate::common::compile_with("app t.x \"X\"\nflow f() {\n    return\n}\n", &[])
            .expect_err("fails");
        let d = &err[0];
        assert_eq!(d.code, "E003");
        assert!(
            d.message.contains("Write `action` in its place"),
            "{}",
            d.message
        );
    }

    phase e004_number_out_of_range;
    {
        expect(
            "E004",
            "fn f() -> Int {\n    return 99999999999999999999\n}",
        );
    }

    phase e005_unknown_escape;
    {
        expect("E005", "fn f() -> Text {\n    return \"a\\q\"\n}");
    }
}

tilo_test_env::scenario! {
    /// E010 to E019: headers, declarations, names and defaults.
    fn declaration_and_name_errors_e010_to_e019;

    phase e010_missing_app_header;
    {
        let err = tilolang::compile_package("fn f() -> Int {\n    return 1\n}\n", &IdsLock::new(), &[])
            .expect_err("fails");
        assert_eq!(err.first().map(|d| d.code.as_str()), Some("E010"));
    }
}

tilo_test_env::scenario! {
    /// E020 to E029: types, fields, arguments and returns.
    fn type_errors_e020_to_e029;

    phase e022_names_a_parameter_no_form_can_ask_for;
    // A parameter no form can ask for says so where the action is run short, naming the action,
    // the parameter and its type, rather than reading as one the person forgot.
    {
        let body = "action remind(at: Time, headers: Bytes) {\n}\naction go() {\n    remind(now)\n}";
        let d = crate::common::compile_with(&format!("app t.x \"X\"\n{body}\n"), &[])
            .expect_err("a form cannot ask for a bytes value");
        let message = &d[0].message;
        assert_eq!(d[0].code, "E022");
        assert!(
            message.contains("remind") && message.contains("headers") && message.contains("Bytes"),
            "{message}"
        );
    }
}

tilo_test_env::scenario! {
    /// E030 to E037: the writes a merge kind refuses, and matches over variants.
    fn merge_and_match_errors_e030_to_e037;

    phase e030_plus_equals_on_a_register;
    // USER REQUIREMENT (2026-10-20): "The compiler rejects mutations that would lose intent, for
    // example `+=` on a `register`."
    {
        let body = with_c("action a(c: C) {\n    c.r += 1\n}");
        expect("E030", &body);
        let msg = tilolang::compile_package(&format!("app t.x \"X\"\n{body}\n"), &IdsLock::new(), &[])
            .expect_err("fails");
        assert!(
            msg.iter().any(|d| d.message.contains("merge counter")),
            "{msg:?}"
        );
    }

    phase e035_match_is_exhaustive_and_names_the_missing_variants;
    // USER REQUIREMENT (2026-10-20): "Exhaustive `match e { .a => expr_or_block, .b(x, y) => ...,
    // }` as an expression (error with the missing variants listed)."
    {
        let body =
            format!("{E}fn f(s: Shape) -> Int {{\n    match s {{\n        .dot => 0,\n    }}\n}}");
        expect("E035", &body);
        let msg = tilolang::compile_package(&format!("app t.x \"X\"\n{body}\n"), &IdsLock::new(), &[])
            .expect_err("fails");
        assert!(
            msg.iter()
                .any(|d| d.code == "E035" && d.message.contains(".line") && d.message.contains(".box")),
            "{msg:?}"
        );
    }
}

const E: &str = "enum Shape {\n    dot\n    line(len: Int)\n    box(w: Int, h: Int)\n}\n";

tilo_test_env::scenario! {
    /// E060 to E080: views, view state, bindings, references and maps.
    fn view_and_reference_errors_e060_to_e080;

    phase e065_bare_option_words_suggest_the_dot_form;
    // USER REQUIREMENT (2026-10-20): layout and UI options are typed enums; "bare words are no
    // longer accepted there (error suggesting the dot form)".
    {
        let body = "view v() {\n    stack(gap: section) {\n        spacer\n    }\n}";
        expect("E065", body);
        let msg = tilolang::compile_package(&format!("app t.x \"X\"\n{body}\n"), &IdsLock::new(), &[])
            .expect_err("fails");
        assert!(
            msg.iter().any(|d| d.message.contains(".section")),
            "{msg:?}"
        );
    }

    phase e067_open_takes_a_resource_from_a_view;
    {
        expect("E067", "view v() {\n    button(\"x\", on: open(1))\n}");
        expect(
            "E067",
            &with_c(
                "view w(c: C, n: Int) {\n    text(n)\n}\nview v(c: C) {\n    button(\"x\", on: open(c, view: w))\n}",
            ),
        );
    }

    phase a_map_field_is_read_as_a_whole;
    {
        // A map field reads whole anywhere, to hand it to a call that writes it or a record that
        // holds it, as a view hands one to a component.
        let got = codes("type C {\n    m: Map<Int>\n}\nfn f(c: C) -> Map<Int> {\n    return c.m\n}");
        assert!(got.is_empty(), "a map field reads as a whole: {got:?}");
    }
}

tilo_test_env::scenario! {
    /// The shape of diagnostics: every error, its position, and the signature another package's fn is checked against.
    fn diagnostics_are_all_reported_with_their_positions;

    phase another_packages_fn_is_checked_against_its_own_signature;
    {
        let lib =
            compile("app so.tilo.lib \"Lib\"\nfn double(x: Int) -> Int {\n    return x * 2\n}\n").meta;
        // Its arguments and its result, as the package declares them.
        assert_eq!(
            codes_with(
                "use so.tilo.lib as lib\nfn f() -> Int {\n    return lib.double(1) + 1\n}",
                std::slice::from_ref(&lib),
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            codes_with(
                "use so.tilo.lib as lib\nfn f() -> Int {\n    return lib.double(\"x\")\n}",
                std::slice::from_ref(&lib),
            ),
            vec!["E020"]
        );
        assert_eq!(
            codes_with(
                "use so.tilo.lib as lib\nfn f() -> Int {\n    return lib.double(1, 2)\n}",
                std::slice::from_ref(&lib),
            ),
            vec!["E022"]
        );
        assert_eq!(
            codes_with(
                "use so.tilo.lib as lib\nfn f() -> Int {\n    return lib.doubled(1)\n}",
                std::slice::from_ref(&lib),
            ),
            vec!["E014"]
        );
        assert_eq!(
            codes_with(
                "use so.tilo.lib as lib\nfn f() -> Int {\n    return lib.double\n}",
                &[lib],
            ),
            vec!["E026"],
            "a fn is called, not a value"
        );
    }

    phase all_errors_are_reported_not_only_the_first;
    {
        let got = codes("fn f() -> Int {\n    return zzz\n}\nfn g() -> Int {\n    return \"x\"\n}");
        assert!(
            got.contains(&"E014".to_string()) && got.contains(&"E020".to_string()),
            "{got:?}"
        );
    }

    phase diagnostics_carry_positions_and_json;
    {
        let err = tilolang::compile_package(
            "app t.x \"X\"\nfn f() -> Int {\n    return zzz\n}\n",
            &IdsLock::new(),
            &[],
        )
        .expect_err("fails");
        let d = err.first().expect("one");
        assert_eq!((d.line, d.col), (3, 12));
        assert!(d.render("app.tl").starts_with("app.tl:3:12: E014 "));
        let json = tilolang::diagnostics_json(&err);
        assert!(json.contains("\"code\": \"E014\""));
    }
}

const MIGRATED: &str = "type Item {\n    title: Text\n    shelf: Text\n}\n\ntype Shelf {\n    name: Text\n    items: Collection<Item>\n}\n\ntype Store {\n    shelves: Collection<Shelf>\n    items: Collection<Item>\n}\n";

tilo_test_env::scenario! {
    /// What the metadata offers of a package's actions: commands, places, labels and entries.
    fn a_packages_actions_are_offered_as_commands_with_their_parameters;

    phase a_migration_is_never_offered;
    {
        let migration = "/// Puts each item on the first shelf.\nmigration action shelve(s: Store) {\n    if let first = s.shelves.first() {\n        for i in s.items {\n            first.items.move(i, to: first.items.len())\n        }\n    }\n}\n";
        let compiled = crate::common::compile_body(&format!("{MIGRATED}\n{migration}"));
        let shelve = compiled
            .meta
            .actions
            .iter()
            .find(|a| a.name == "shelve")
            .unwrap();
        assert!(shelve.is_migration());
        assert!(
            compiled.meta.offered_actions().all(|a| a.name != "shelve"),
            "a migration is never offered"
        );
        assert_eq!(compiled.meta.migrations().count(), 1);
    }

    phase only_a_migration_keeps_the_ids_of_what_it_inserts;
    {
        // Anything but a migration that inserts an item naming its id is refused.
        let names = "action add(s: Store) {\n    s.items.insert(Item(title: \"\", shelf: \"\"), id: \"x\")\n}\n";
        assert_eq!(crate::common::codes(&format!("{MIGRATED}\n{names}")), ["E022"]);
    }

    phase every_action_is_offered_and_no_word_hides_one;
    {
        // An action is a thing somebody does: a person from a menu, an agent from its choices, a
        // program by name. None of them is kept out of the list to reserve it for a gesture.
        let compiled = crate::common::compile_body(
            "type Task {\n    title: Text\n    at: Int\n}\n\n\
         action place(t: Task, at: Int) {\n    t.at = at\n}\n\n\
         action rename(t: Task, title: Text) {\n    t.title = title\n}\n",
        );
        let offered: Vec<&str> = compiled
            .meta
            .offered_actions()
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(offered, ["place", "rename"], "both are offered as they are");
        // An action that takes a `File` is offered as any other: a person gives the file with
        // the chooser, and a caller outside the window names content it put in the workspace.
        let with_file = crate::common::compile_body(
            "type Note {\n    body: Text\n}\n\n\
         action import(n: Note, file: File) {\n    n.body = file.name\n}\n",
        );
        let import = with_file
            .meta
            .actions
            .iter()
            .find(|a| a.name == "import")
            .unwrap();
        assert!(import.takes_a_file());
        assert!(
            with_file.meta.offered_actions().any(|a| a.name == "import"),
            "an action that takes a file is offered"
        );
        // `internal` is no word an action is marked with: it names nothing at the start of an item.
        assert_eq!(
            crate::common::codes(
                "type Task {\n    title: Text\n    at: Int\n}\n\n\
             internal action place(t: Task, at: Int) {\n    t.at = at\n}\n"
            ),
            ["E003"]
        );
    }

    phase two_commands_that_write_one_field_from_a_value_they_ask_for_are_one_command;
    {
        // A command that asks for a when and writes it, a second that asks for another and writes
        // the same field, and a third that writes it without asking: the pair are one command
        // under two names, and the preset is a command of its own.
        let when =
            "type Day {\n    day: Text\n}\ntype Task {\n    title: Text\n    due: Option<Day>\n}\n";
        let schedule = "action schedule(t: Task, due: Option<Day>) {\n    t.due = due\n}\n";
        let preset = "action due_none(t: Task) {\n    t.due = .none\n}\n";
        assert_eq!(
            crate::common::codes(&format!("{when}{schedule}{preset}")),
            Vec::<String>::new()
        );
        let snooze = "action snooze(t: Task, until: Option<Day>) {\n    t.due = until\n}\n";
        assert_eq!(
            crate::common::codes(&format!("{when}{schedule}{snooze}")),
            ["E120"]
        );
    }

    phase a_place_a_view_supplies_is_an_option_after_the_target_and_named_above;
    {
        let task = "type Task {\n    title: Text\n}\n";
        let places = |param: &str| {
            crate::common::codes(&format!(
                "{task}action move_under(t: Task, {param}) {{\n    t.title = \"x\"\n}}\n"
            ))
        };
        assert_eq!(places("above: Option<Task> (above)"), Vec::<String>::new());
        assert_eq!(places("above: Option<Task> (below)"), ["E054"]);
        assert_eq!(places("above: Task (above)"), ["E055"]);
        assert_eq!(
            crate::common::codes(&format!(
                "{task}action move_under(t: Task, x: Text, above: Option<Task> (above)) {{\n    x = \"x\"\n}}\n"
            )),
            ["E053"],
            "a place follows the target it is offered on"
        );
        assert_eq!(
            crate::common::codes(&format!(
                "{task}view show_task(t: Task (above)) {{\n    ui.Text(t.title)\n}}\n"
            )),
            ["E052"],
            "only an action is offered on an item, so only its parameters have places"
        );
        assert_eq!(
            places("above: Option<Task> (above) = .none"),
            ["E056"],
            "a place is written after the type and takes no default"
        );
        let misplaced = crate::common::compile_with(
            &format!("app t.x \"X\"\n{task}action move_under(t: Task, above: Option<Task> = .none (above)) {{\n    t.title = \"x\"\n}}\n"),
            &[],
        )
        .err()
        .and_then(|d| d.into_iter().find(|d| d.code == "E003"))
        .map_or_else(
            || panic!("a place after a default says where it goes"),
            |d| d.message,
        );
        assert!(
            misplaced.contains("right after the parameter's type"),
            "the error says where a place is written: {misplaced}"
        );
    }

    phase a_parameters_label_is_written_after_its_type_and_only_where_a_person_gives_it;
    {
        let task = "type Task {\n    title: Text\n    done: Bool\n}\n";
        let labeled = |param: &str| {
            crate::common::codes(&format!(
                "{task}action finish(t: Task, {param}) {{\n    t.done = true\n}}\n"
            ))
        };
        assert_eq!(
            labeled("done: Bool (label: \"On the done list\") = true"),
            Vec::<String>::new()
        );
        assert_eq!(
            crate::common::codes(&format!(
                "{task}view show_task(t: Task, done: Bool (label: \"Done\")) {{\n    ui.Text(t.title)\n}}\n"
            )),
            ["E057"],
            "only an action's parameters are given to a person, so only they name one"
        );
        assert_eq!(
            crate::common::codes(&format!(
                "{task}enum Seen {{\n    once(at: Int (label: \"Seen when\"))\n}}\n"
            )),
            ["E057", "E110"],
            "a variant's field holds a value nothing gives, so it names none"
        );
        assert_eq!(
            labeled("above: Option<Task> (above, label: \"Above\")"),
            ["E003"],
            "a parameter says one thing of itself, a place or a label"
        );
        assert_eq!(
            labeled("done: Bool (name: \"On the done list\")"),
            ["E003"],
            "`label` is the option a parameter takes"
        );
        assert_eq!(
            labeled("done: Bool (label: \"{t.title}\") = true"),
            ["E003"],
            "a label is words as they read, not an interpolation"
        );
        assert_eq!(
            labeled("done: Bool (label: \"  \") = true"),
            ["E057"],
            "a label says what the parameter holds"
        );
        let misplaced = crate::common::compile_with(
            &format!("app t.x \"X\"\n{task}action finish(t: Task, done: Bool = true (label: \"On the done list\")) {{\n    t.done = done\n}}\n"),
            &[],
        )
        .err()
        .and_then(|d| d.into_iter().find(|d| d.code == "E003"))
        .map_or_else(
            || panic!("a label after a default says where it goes"),
            |d| d.message,
        );
        assert!(
            misplaced.contains("right after the parameter's type"),
            "the error says where a label is written: {misplaced}"
        );
    }

    phase an_entry_fills_the_actions_one_text_parameter;
    {
        let task = "type Task {\n    title: Text\n}\n\
action add(t: Task, title: Text = \"\") {\n    t.title = title\n}\n\
action twice(t: Task, one: Text = \"\", two: Text = \"\") {\n    t.title = one + two\n}\n\
action finish(t: Task) {\n    t.title = \"x\"\n}\n\
view places<T>(t: T, entry: Option<Action> = .none) {\n    if let create = entry {\n        std.add_entry(\"x\", create)\n    }\n}\n\
view card<T>(t: T, on_confirm: Option<Action> = .none) {\n    if let confirm = on_confirm {\n        ui.Button(\"Go\") {\n            on press: confirm\n        }\n    }\n}\n";
        let entry = |made: &str| {
            crate::common::codes(&format!(
                "{task}view home(t: Task) {{\n    places(t, entry: .some({made}))\n}}\n"
            ))
        };
        assert_eq!(
            entry("add(t)"),
            Vec::<String>::new(),
            "the action's one `Text` parameter is what the words nothing else takes fill"
        );
        assert_eq!(
            entry("finish(t)"),
            ["E068"],
            "an action with no `Text` parameter has nothing for an entry to fill"
        );
        assert_eq!(
            entry("twice(t)"),
            ["E068"],
            "an action with two `Text` parameters leaves the words no one of them"
        );
        let callback = |made: &str| {
            crate::common::codes(&format!(
                "{task}view home(t: Task) {{\n    card(t, on_confirm: .some({made}))\n}}\n"
            ))
        };
        for made in ["finish(t)", "twice(t)", "add(t)"] {
            assert_eq!(
                callback(made),
                Vec::<String>::new(),
                "a sub-view's maybe-action that no entry submits is a callback, which takes any action: {made}"
            );
        }
        let marked = crate::common::compile_with(
            &format!("app t.x \"X\"\n{task}action note(t: Task, title: Text (entry) = \"\") {{\n    t.title = title\n}}\n"),
            &[],
        )
        .err()
        .and_then(|d| d.into_iter().find(|d| d.code == "E003"))
        .map_or_else(
            || panic!("the marker says nothing"),
            |d| d.message,
        );
        assert!(
            marked.contains("one `Text` parameter"),
            "the error says why the marker is gone: {marked}"
        );
    }
}

const SHELF: &str = "type Book {\n    title: Text\n    notes: Collection<Book>\n}\n\ntype Shelf {\n    books: Collection<Book>\n}\n";

fn with_shelf(rest: &str) -> String {
    format!("{SHELF}{rest}")
}

tilo_test_env::scenario! {
    /// E143: what an `initial action` may be, which the platform applies as each resource of its
    /// type is made.
    fn initial_content_e143;

    phase an_initial_action_is_never_offered_and_names_its_type;
    {
        let compiled = crate::common::compile_body(&with_shelf(
            "initial action stock(s: Shelf) {\n    s.books.insert(Book(title: \"Dune\"))\n}\n",
        ));
        let stock = compiled.meta.actions.iter().find(|a| a.name == "stock").unwrap();
        assert!(stock.is_initial());
        assert!(compiled.meta.offered_actions().all(|a| a.name != "stock"));
        assert!(compiled.meta.callable_actions().all(|a| a.name != "stock"));
        let shelf = compiled.meta.type_named("Shelf").unwrap().id.clone();
        assert_eq!(compiled.meta.initial_of(&shelf).map(|a| a.name.as_str()), Some("stock"));
    }

    phase it_takes_only_a_resource_of_its_own_package;
    {
        expect("E143", &with_shelf("initial action stock(n: Int) {\n}\n"));
        expect("E143", &with_shelf("initial action stock(s: Shelf, title: Text) {\n}\n"));
        expect("E143", &with_shelf("initial action stock(s: Shelf) -> Int {\n    1\n}\n"));
        expect("E143", &with_shelf("initial action stock(s: Shelf) uses time {\n}\n"));
    }

    phase a_type_has_one;
    {
        expect(
            "E143",
            &with_shelf("initial action a(s: Shelf) {\n}\n\ninitial action b(s: Shelf) {\n}\n"),
        );
    }

    phase it_calls_no_action_and_nothing_calls_it;
    {
        expect(
            "E143",
            &with_shelf("action add(s: Shelf) {\n    s.books.insert(Book(title: \"Dune\"))\n}\n\ninitial action stock(s: Shelf) {\n    add(s)\n}\n"),
        );
        expect(
            "E143",
            &with_shelf("initial action stock(s: Shelf) {\n}\n\naction again(s: Shelf) {\n    stock(s)\n}\n"),
        );
    }

    phase content_that_makes_itself_again_is_refused;
    {
        let got = crate::common::compile_with(
            &format!(
                "app t.x \"X\"\n{}",
                with_shelf("initial action start(b: Book) {\n    b.notes.insert(Book(title: \"Inside\"))\n}\n")
            ),
            &[],
        )
        .expect_err("a book that starts with a book never ends");
        let d = got.iter().find(|d| d.code == "E143").expect("E143");
        assert!(d.message.contains("would never end"), "{}", d.message);
    }
}

tilo_test_env::scenario! {
    /// E144: the fields a type's readers are named by: a `Bool` that hands a record to every
    /// member, a `Set<Actor>` of the people who read it.
    fn reader_fields_e144;

    phase a_reader_rule_names_a_field_of_the_right_type;
    {
        let typed = |readers: &str| {
            format!("type Draft (readers: {readers}) {{\n    sent: Bool\n    to: Set<Actor>\n    note: Text\n}}\n")
        };
        for fine in ["author", "author until sent", "to"] {
            assert!(!codes(&typed(fine)).contains(&"E144".to_owned()), "{fine} reads");
        }
        for wrong in ["author until note", "author until gone", "note", "gone"] {
            expect("E144", &typed(wrong));
        }
    }
}

tilo_test_env::scenario! {
    /// E145: a record a field holds is read by whoever reads its holder, so its type names no
    /// readers of its own; kept in a collection, the same type may.
    fn held_readers_e145;

    phase a_held_record_names_no_readers_of_its_own;
    {
        let held = |draft: &str, field: &str| {
            format!("type Draft{draft} {{\n    sent: Bool\n}}\n\ntype Desk {{\n    {field}\n}}\n")
        };
        expect("E145", &held(" (readers: author)", "draft: Draft"));
        expect("E145", &held(" (readers: author until sent)", "draft: Draft"));
        for (draft, field) in [
            (" (readers: author)", "drafts: List<Draft>"),
            ("", "draft: Draft"),
        ] {
            assert!(
                !codes(&held(draft, field)).contains(&"E145".to_owned()),
                "{draft} {field} is read as its holder is"
            );
        }
    }
}

tilo_test_env::scenario! {
    /// E062: `bind: typed.at(i)` binds a place of a `List<Text>` of view state to a control that
    /// takes text, with the place by position.
    fn bind_at_e062;

    phase a_place_binds_only_a_list_of_texts;
    {
        let form = |state: &str, bind: &str| {
            format!(
                "type Desk {{\n    name: Text\n}}\n\nview form(d: Desk) {{\n    state typed: {state}\n    ui.TextInput(bind: {bind}, placeholder: \"Value\")\n}}\n"
            )
        };
        expect("E062", &form("List<Int> = []", "typed.at(0)"));
        expect("E062", &form("Text = \"\"", "typed.at(0)"));
        expect("E062", &form("List<Text> = []", "typed.at(place: 0)"));
        assert!(
            !codes(&form("List<Text> = []", "typed.at(0)")).contains(&"E062".to_owned()),
            "a place of a list of texts binds a text input"
        );
    }
}

tilo_test_env::scenario! {
    /// E090: an action's `shows:` names what the person asked to allow it reads: a parameter, or
    /// a field of the record one takes, each shown as text unless it says how.
    fn shows_e090;

    phase what_an_ask_shows_is_declared_on_the_action;
    {
        let sends = |shows: &str| {
            format!(
                "type Draft {{\n    to: Text\n    subject: Text\n    body: Text\n}}\n\naction send(d: Draft, note: Text) (shows: {shows}) {{\n    d.subject = note\n}}\n"
            )
        };
        let compiled = compile(&format!(
            "app t.x \"X\"\n{}",
            sends("[(d.to, .addresses), d.subject, (d.body, .long), (note, .text)]")
        ));
        let send = compiled
            .meta
            .actions
            .iter()
            .find(|action| action.name == "send")
            .expect("send is declared");
        let shown: Vec<_> = send
            .shows
            .iter()
            .map(|shown| {
                (
                    shown.param.as_str(),
                    shown.field.as_deref(),
                    shown.render.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("d", Some("to"), Some("addresses")),
                ("d", Some("subject"), None),
                ("d", Some("body"), Some("long")),
                ("note", None, None),
            ]
        );
        expect("E090", &sends("[d.cc]"));
        expect("E090", &sends("[e.to]"));
        expect("E090", &sends("[(d.to, .loud)]"));
        expect("E090", &sends("d.to"));
    }

    phase an_ask_shows_what_a_fn_of_the_app_answers_for_parameters;
    {
        // The fn may be declared after the action that shows it.
        let sends = |shows: &str| {
            format!(
                "type Draft {{\n    to: Text\n}}\n\naction send(d: Draft, note: Text) (shows: {shows}) {{\n    d.to = note\n}}\n\nfn invites(note: Text) -> List<Text> {{\n    note.split(\",\")\n}}\n\nfn first(d: Draft, note: Text) -> Text {{\n    d.to + note\n}}\n"
            )
        };
        let compiled = compile(&format!(
            "app t.x \"X\"\n{}",
            sends("[(invites(note), .addresses), first(d, note)]")
        ));
        let fns: std::collections::BTreeMap<&str, &str> = compiled
            .meta
            .fns
            .iter()
            .map(|f| (f.name.as_str(), f.id.as_str()))
            .collect();
        let send = compiled
            .meta
            .actions
            .iter()
            .find(|action| action.name == "send")
            .expect("send is declared");
        let shown: Vec<_> = send
            .shows
            .iter()
            .map(|shown| {
                let call = shown.call.as_ref().expect("each entry calls a fn");
                (
                    shown.param.as_str(),
                    call.function.as_str(),
                    call.args.clone(),
                    shown.render.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("invites", fns["invites"], vec!["note".to_owned()], Some("addresses")),
                ("first", fns["first"], vec!["d".to_owned(), "note".to_owned()], None),
            ],
            "each call names its fn by id and the parameters it is given"
        );
        // A call of something that is no fn of the app, of a fn on what is no parameter, on a
        // field, on too few parameters or on parameters of other types is refused.
        expect("E090", &sends("[nothing(note)]"));
        expect("E090", &sends("[send(d, note)]"));
        expect("E090", &sends("[invites(other)]"));
        expect("E090", &sends("[invites(d.to)]"));
        expect("E090", &sends("[first(d)]"));
        expect("E090", &sends("[invites(d)]"));
        expect("E090", &sends("[std.trim(note)]"));
    }
}

tilo_test_env::scenario! {
    /// E146 and E147: what an app's header says of its windows. A window is the person's own
    /// where the app says so or keeps each member's own resources, and a root kept for each
    /// document is one the app declares by name.
    fn window_declarations_e146_e147;

    phase windows_are_personal_where_the_app_says_so_or_its_resources_are_own;
    {
        let app = |options: &str| {
            compile(&format!("app t.x \"X\" ({options})\ntype Pane {{\n    n: Int\n}}\n")).meta
        };
        assert!(app("windows: .personal").windows_are_personal());
        assert!(app("resources: .own").windows_are_personal());
        assert!(!app("windows: .shared").windows_are_personal());
        assert!(!app("category: .utility").windows_are_personal());
        assert_eq!(
            codes_header("resources: .own, windows: .personal", ""),
            ["E146"],
            "`.own` already makes them personal"
        );
        assert_eq!(codes_header("windows: .mine", ""), ["E003"]);
        assert_eq!(codes_header("windows: .personal, windows: .shared", ""), ["E003"]);
    }

    phase a_document_root_is_one_the_app_names;
    {
        let book = "type Book {\n    title: Text\n}\nview book(b: Book) {\n    text(b.title)\n}\ndefault view book for Book\n";
        let fine = compile(&format!("app t.x \"X\" (document: book)\n{book}root book: Book\n"));
        assert_eq!(fine.meta.each_document, ["book"]);
        assert!(compile(&format!("app t.x \"X\"\n{book}root book: Book\n")).meta.each_document.is_empty());
        // A name no root has, a root without a name, and an app with no named root at all.
        let fault = |options: &str, root: &str| {
            let src = format!("app t.x \"X\" ({options})\n{book}{root}\n");
            compile_with(&src, &[]).expect_err("refused")
        };
        let other = fault("document: shelf", "root book: Book");
        assert_eq!(other.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["E147"]);
        assert!(other[0].line == 1, "{other:#?}");
        assert!(other[0].message.contains("its named roots are `book`"), "{other:#?}");
        let unnamed = fault("document: Book", "root Book");
        assert_eq!(unnamed.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["E147"]);
        assert!(unnamed[0].message.contains("`root book: Book`"), "{unnamed:#?}");
        let none = fault("document: book", "");
        assert_eq!(none.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["E147"]);
        assert!(none[0].message.contains("declares no named root"), "{none:#?}");
        assert_eq!(codes_header("document: book, document: book", ""), ["E003"]);
    }

    phase a_document_item_is_a_record_of_a_collection_the_root_holds;
    {
        let shelf = "type Book {\n    title: Text\n}\ntype Shelf {\n    name: Text\n    books: Collection<Book>\n}\nview book(b: Book) {\n    text(b.title)\n}\nview shelf(s: Shelf) {\n    text(s.name)\n}\ndefault view book for Book\ndefault view shelf for Shelf\nroot shelf: Shelf\n";
        let fine = compile(&format!("app t.x \"X\" (document: shelf.books)\n{shelf}"));
        assert!(fine.meta.windows_hold_documents());
        assert!(fine.meta.each_document.is_empty(), "the shelf stays the workspace's");
        let fault = |items: &str| {
            compile_with(&format!("app t.x \"X\" (document: shelf.{items})\n{shelf}"), &[])
                .expect_err("refused")
        };
        // A field the root does not have, and one that is no collection of records.
        for (items, says) in [("songs", "are `shelf.books`"), ("name", "are `shelf.books`")] {
            let refused = fault(items);
            assert_eq!(refused.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["E147"]);
            assert!(refused[0].line == 1, "{refused:#?}");
            assert!(refused[0].message.contains(says), "{refused:#?}");
        }
        assert_eq!(codes_header("document: shelf.", ""), ["E003"]);
    }
}

/// Error codes reported for a module whose `app` header carries `options`.
fn codes_header(options: &str, body: &str) -> Vec<String> {
    match compile_with(&format!("app t.x \"X\" ({options})\n{body}\n"), &[]) {
        Ok(_) => Vec::new(),
        Err(d) => d.into_iter().map(|d| d.code).collect(),
    }
}

/// A view whose button runs `steps` as its handler, over a slide with an action that answers a
/// `Text` and one that answers nothing.
fn handler(steps: &str) -> String {
    format!(
        "type Slide {{\n    title: Text\n}}\n\
         action make(s: Slide) -> Text {{\n    return s.id()\n}}\n\
         action bump(s: Slide) {{\n    s.title = \"bumped\"\n}}\n\
         view editor(s: Slide) {{\n    state editing: Text = \"\"\n    state count: Int = 0\n    \
         state picked: Option<Text> = .none\n    \
         ui.Button(\"Go\") {{\n        on press: {{\n{steps}        }}\n    }}\n}}\n"
    )
}

tilo_test_env::scenario! {
    /// E148: a handler's `let` takes the answer an action gives, so an action that answers
    /// nothing has none to hold, and the answer is the action's declared type: the steps after
    /// the binding read it as that type.
    fn handler_binds_an_actions_answer_e148;

    phase an_action_that_answers_nothing_has_no_answer_to_bind;
    {
        let got = handler("            let a = bump(s)\n            set(editing, \"\")\n");
        let refused = compile_with(&format!("app t.x \"X\"\n{got}"), &[]).expect_err("refused");
        assert_eq!(
            refused.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(),
            ["E148"],
            "{refused:#?}"
        );
        assert!(
            refused[0].message.contains("`bump` answers nothing"),
            "{refused:#?}"
        );
        // An action value that is no call of a declared action has no answer either.
        let none = handler("            let a = set(count, 1)\n            set(editing, \"\")\n");
        let refused = compile_with(&format!("app t.x \"X\"\n{none}"), &[]).expect_err("refused");
        assert!(
            refused.iter().any(|d| d.code == "E148"),
            "{refused:#?}"
        );
    }

    phase a_binding_after_a_binding_reads_both_answers;
    {
        // The steps after a binding may bind another action's answer: each waits for its own.
        let twice = handler(
            "            let first = make(s)\n            let second = make(s)\n            set(editing, second)\n",
        );
        let got = codes(&twice);
        assert!(got.is_empty(), "{got:?}\n{twice}");
    }

    phase steps_after_the_binding_take_what_the_event_carries;
    {
        // What a field's `submit` carries is one of the action's arguments, as an event value
        // is anywhere: the steps it runs read it as they read the answer.
        let source = "type Slide {\n    title: Text\n}\n\
             action retitle(s: Slide, title: Text) -> Text {\n    s.title = title\n    return s.id()\n}\n\
             view editor(s: Slide) {\n    state editing: Text = \"\"\n    \
             ui.TextInput(placeholder: \"Title\") {\n        \
             on submit(text: Text): {\n            let id = retitle(s, text)\n            set(editing, id)\n        }\n    \n}}\n";
        let got = codes(source);
        assert!(got.is_empty(), "{got:?}\n{source}");
    }

    phase the_answer_is_the_actions_declared_type;
    {
        let fine = handler("            let id = make(s)\n            set(editing, id)\n");
        let diags = codes(&fine);
        assert!(diags.is_empty(), "{diags:?}\n{fine}");
        // The binding is `Text`, not the action: an `Int` state cannot take it.
        let wrong = handler("            let id = make(s)\n            set(count, id)\n");
        let got = codes(&wrong);
        assert!(got.iter().any(|c| c == "E020"), "{got:?}\n{wrong}");
    }
}

tilo_test_env::scenario! {
    /// E156: only the last step of a handler runs, so an action written before it would be
    /// dropped. It is refused instead, naming `.then`, which chains it as a step that runs.
    fn a_handler_step_that_is_an_action_chains_with_then_e156;

    phase an_action_before_the_last_step_is_refused;
    {
        let got = handler("            bump(s)\n            set(editing, \"\")\n");
        let refused = compile_with(&format!("app t.x \"X\"\n{got}"), &[]).expect_err("refused");
        assert_eq!(
            refused.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(),
            ["E156"],
            "{refused:#?}"
        );
        assert!(
            refused[0].message.contains("chain it with `.then`"),
            "{refused:#?}"
        );
        // One that answers a value is dropped just the same.
        let answering = handler("            make(s)\n            set(editing, \"\")\n");
        let got = codes(&answering);
        assert!(got.iter().any(|code| code == "E156"), "{got:?}");
    }

    phase the_last_step_is_the_action_the_handler_runs;
    {
        let fine = handler("            set(editing, \"\")\n            bump(s)\n");
        let got = codes(&fine);
        assert!(got.is_empty(), "{got:?}\n{fine}");
        let chained = handler("            bump(s).then(set(editing, \"\"))\n");
        let got = codes(&chained);
        assert!(got.is_empty(), "{got:?}\n{chained}");
        // A view's `set` is a step its code performs where it stands: several of them run, and
        // none waits to be chained.
        let steps = handler(
            "            set(editing, \"uno\")\n            set(editing, \"dos\")\n            set(count, 2)\n",
        );
        let got = codes(&steps);
        assert!(got.is_empty(), "{got:?}\n{steps}");
        // A control statement may be the last step, and each arm's action is the one the
        // handler applies: an `if` and a `match` alike.
        let conditional = handler(
            "            if count == 0 {\n                bump(s)\n            } else {\n                set(editing, \"\")\n            }\n",
        );
        let got = codes(&conditional);
        assert!(got.is_empty(), "{got:?}\n{conditional}");
        let matched = handler(
            "            match picked {\n                .some(_) => bump(s),\n                .none => set(editing, \"\"),\n            }\n",
        );
        let got = codes(&matched);
        assert!(got.is_empty(), "{got:?}\n{matched}");
    }

    phase an_action_inside_a_control_statement_before_the_last_step_is_refused;
    {
        // An action call inside a step's body is dropped just as a bare one is: the step is a
        // statement, and only the handler's last expression is applied. Each form is refused,
        // so none compiles to a call that never runs.
        let refused = [
            (
                "if",
                "            if count == 0 {\n                bump(s)\n            }\n            set(editing, \"\")\n",
            ),
            (
                "match",
                "            match picked {\n                .some(_) => bump(s),\n                .none => set(editing, \"\"),\n            }\n            set(editing, \"\")\n",
            ),
            (
                "if let",
                "            if let p = picked {\n                bump(s)\n            }\n            set(editing, \"\")\n",
            ),
            (
                "block",
                "            {\n                bump(s)\n            }\n            set(editing, \"\")\n",
            ),
            (
                "loop",
                "            for i in 0..2 {\n                bump(s)\n            }\n            set(editing, \"\")\n",
            ),
            (
                "chained action",
                "            bump(s).then(set(editing, \"\"))\n            set(editing, \"\")\n",
            ),
        ];
        for (form, step) in refused {
            let got = handler(step);
            let refused = compile_with(&format!("app t.x \"X\"\n{got}"), &[])
                .expect_err(&format!("the {form} is refused"));
            assert_eq!(
                refused.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(),
                ["E156"],
                "{form}: {refused:#?}"
            );
            assert!(
                refused[0].message.contains("chain") && refused[0].message.contains("`.then`"),
                "{form}: {refused:#?}"
            );
        }
    }
}

tilo_test_env::scenario! {
    /// E151: an action's address names a package, and a call reaches only the packages the
    /// code names with `use` (or is, for its own). A raw address of a package this compile was
    /// given and the code never names is one nothing reaches, so it is refused where it is
    /// written, saying the `use` it needs. An id no package of the compile has is a device's
    /// provider, answered however the app names it.
    fn a_raw_address_names_a_package_the_code_uses_e151;

    phase an_address_of_an_unnamed_package_is_refused_by_name;
    {
        let refused = compile_with(
            "app t.x \"X\"\nfn f() -> Text {\n    return \"so.tilo.todo/todo-list#add\"\n}\n",
            &[todo_meta()],
        )
        .expect_err("an address of an unnamed package reaches nothing");
        let said = refused
            .iter()
            .find(|d| d.code == "E151")
            .unwrap_or_else(|| panic!("{refused:#?}"));
        assert!(
            said.message.contains("use so.tilo.todo as todo"),
            "{}",
            said.message
        );
    }

    phase an_address_a_verb_completes_names_its_package_too;
    {
        // `"tilo.vault/vault#{verb}"`: the leading words are the address, and the verb
        // completed where the call runs names no other package.
        let got = codes_with(
            "fn f(verb: Text) -> Text {\n    return \"so.tilo.todo/todo-list#{verb}\"\n}\n",
            &[todo_meta()],
        );
        assert!(got.iter().any(|code| code == "E151"), "{got:?}");
    }

    phase a_package_the_code_names_may_be_addressed;
    {
        let got = codes_with(
            "use so.tilo.todo as todo\nfn f() -> Text {\n    return \"so.tilo.todo/todo-list#add\"\n}\n",
            &[todo_meta()],
        );
        assert!(got.is_empty(), "{got:?}");
    }

    phase the_codes_own_address_is_no_unnamed_package;
    {
        // An app addressing its own actions names a package it is.
        let got = codes("fn f() -> Text {\n    return \"t.x/things#act\"\n}\n");
        assert!(got.is_empty(), "{got:?}");
    }

    phase an_id_no_package_of_this_compile_has_is_a_providers;
    {
        // A device's own provider answers calls addressed at it, package or no package: the
        // address of an id this compile was given nothing under is left as it is written.
        let got = codes("fn f() -> Text {\n    return \"tilo.device/devices#identities\"\n}\n");
        assert!(got.is_empty(), "{got:?}");
    }
}

tilo_test_env::scenario! {
    /// E153: `.id` always reads the record's own id, so a declared field named `id` could never
    /// be read; the checker refuses the name, and the same type compiles once it is renamed.
    fn a_field_named_like_a_record_member_is_refused_e153;

    phase a_field_named_id_is_refused;
    {
        let refused = compile_with(
            "app t.x \"X\"\ntype Run {\n    id: Text\n    title: Text\n}\n",
            &[],
        )
        .expect_err("a field named id is never readable");
        let said = refused
            .iter()
            .find(|d| d.code == "E153")
            .unwrap_or_else(|| panic!("{refused:#?}"));
        assert!(
            said.message.contains(".id") && said.message.contains("record's own"),
            "{}",
            said.message
        );
    }

    phase the_renamed_field_reads;
    {
        let got = codes(
            "type Run {\n    run_id: Text\n    title: Text\n}\n\
             fn f(r: Run) -> Text {\n    return r.run_id\n}\n",
        );
        assert!(got.is_empty(), "{got:?}");
        // The record's own id is still read, and it is no declared field.
        let own = codes("type Run {\n    run_id: Text\n}\nfn f(r: Run) -> Text {\n    return r.id\n}\n");
        assert!(own.is_empty(), "{own:?}");
    }
}

/// Each error code, reported for a source that makes it.
#[test]
fn each_error_code_is_reported_for_a_source_that_makes_it() {
    let cases: Vec<(&str, &str, String)> = vec![
        ("e001_unexpected_character", "E001", "fn f() -> Int {\n    return 1 $ 2\n}".to_owned()),
        ("e002_unterminated_string", "E002", "fn f() -> Text {\n    return \"abc\n}".to_owned()),
        ("e011_duplicate_declaration", "E011", "fn f() -> Int {\n    return 1\n}\nfn f() -> Int {\n    return 2\n}".to_owned()),
        ("e012_duplicate_parameter", "E012", "fn f(a: Int, a: Int) -> Int {\n    return a\n}".to_owned()),
        ("e013_unknown_type", "E013", "fn f(a: Nope) -> Int {\n    return 1\n}".to_owned()),
        ("e014_unknown_name", "E014", "fn f() -> Int {\n    return zzz\n}".to_owned()),
        ("e015_unknown_package", "E015", "use so.nothing.here as n".to_owned()),
        ("e016_name_case", "E016", "type lower {\n}".to_owned()),
        ("e019_default_must_be_literal", "E019", "type T {\n    a: Int = 1 + 2\n}".to_owned()),
        ("e018_root_and_default_view_1", "E018", "type T {\n    n: Int\n}\nroot T".to_owned()),
        ("e018_root_and_default_view_2", "E018", "type T {\n    n: Int\n}\nview v(t: T, n: Int) {\n    text(n)\n}\ndefault view v for T".to_owned()),
        ("e018_root_and_default_view_3", "E018", "enum E {\n    a\n}\nroot E".to_owned()),
        ("e020_type_mismatch", "E020", "fn f() -> Int {\n    return \"x\"\n}".to_owned()),
        ("e021_unknown_field", "E021", with_c("fn f(c: C) -> Int {\n    return c.nope\n}")),
        ("e022_wrong_arguments", "E022", "fn g(a: Int) -> Int {\n    return a\n}\nfn f() -> Int {\n    return g()\n}".to_owned()),
        ("e023_container_outside_field", "E023", "fn f(a: Set<Text>) -> Int {\n    return 1\n}".to_owned()),
        ("e024_operator_operands", "E024", "fn f() -> Int {\n    return 1 + 2.0\n}".to_owned()),
        ("e025_cannot_infer", "E025", "fn f() -> Int {\n    let x = []\n    return 1\n}".to_owned()),
        ("e026_not_a_value", "E026", "fn g() -> Int {\n    return 1\n}\nfn f() -> Int {\n    return g\n}".to_owned()),
        ("e027_unknown_method", "E027", "fn f() -> Int {\n    let a = 1\n    return a.nope()\n}".to_owned()),
        ("e029_missing_return", "E029", "fn f() -> Int {\n}".to_owned()),
        ("e020_an_if_without_else_is_the_option_of_its_branch", "E020", "fn f(b: Bool) -> Int {\n    let x = if b { 1 }\n    return x\n}".to_owned()),
        ("e020_invoke_from_takes_a_resource", "E020", "type C {\n    t: Text\n}\nroot C\naction a(c: C) {\n    c.t = \"x\"\n}\nscenario \"a thing\" -> C {\n    invoke(a(root C), from: 1)\n}\n".to_owned()),
        ("e031_assign_to_a_counter", "E031", with_c("action a(c: C) {\n    c.n = 1\n}")),
        ("e032_invalid_merge_kind", "E032", "type T {\n    b: Bool merge counter\n}".to_owned()),
        ("e033_assign_to_a_container", "E033", with_c("action a(c: C) {\n    c.items = 1\n}")),
        ("e034_arithmetic_assignment_on_text", "E034", with_c("action a(c: C) {\n    c.t += \"x\"\n}")),
        ("e036_unknown_variant_or_payload_1", "E036", format!("{E}fn f() -> Shape {{\n    .circle\n}}")),
        ("e036_unknown_variant_or_payload_2", "E036", format!(
                "{E}fn f(s: Shape) -> Int {{\n    match s {{\n        .dot => 0,\n        .line(a, b) => a,\n        .box(w, h) => w,\n    }}\n}}"
            )),
        ("e037_a_variant_needs_a_known_type", "E037", format!("{E}fn f() -> Int {{\n    let s = .dot\n    return 1\n}}")),
        ("e040_mutation_outside_an_action", "E040", with_c("fn f(c: C) -> Int {\n    c.r = 1\n    return 1\n}")),
        ("e043_fn_calls_an_action", "E043", with_c("action a(c: C) {\n}\nfn f(c: C) -> Int {\n    a(c)\n    return 1\n}")),
        ("e044_try_outside_an_action", "E044", with_c("action a(c: C) {\n}\nfn f(c: C) -> Int {\n    let r = try a(c)\n    return 1\n}")),
        ("e047_builtin_in_the_wrong_form_1", "E047", "fn f() -> Text {\n    return model_call(\"k\", \"x\")\n}".to_owned()),
        ("e047_builtin_in_the_wrong_form_2", "E047", "type C {\n    items: Collection<C>\n}\n/// Adds one.\nprimary action add(c: C) (icon: .plus) {\n    c.items.insert(C())\n}\nview list(c: C) {\n    let offered = actions(c)\n    text(\"{offered.len()}\")\n}".to_owned()),
        ("e050_lambda_outside_a_builtin", "E050", "fn f() -> Int {\n    let g = x -> x\n    return 1\n}".to_owned()),
        ("e051_lambda_expected", "E051", "fn f(l: List<Int>) -> Int {\n    return l.count(1)\n}".to_owned()),
        ("e094_invoke_runs_only_in_a_scenario", "E094", "type C {\n    t: Text\n}\naction a(c: C) {\n    c.t = \"x\"\n}\nfn f(c: C) -> Int {\n    invoke(a(c), by: invoker)\n    1\n}\n".to_owned()),
        ("e066_view_state_misuse_1", "E066", "view v() {\n    state n: Int = 0\n    button(\"x\", on: set(m, 1))\n}".to_owned()),
        ("e066_view_state_misuse_2", "E066", "action a() {\n}\nfn f() -> Int {\n    return 1\n}\naction g() {\n    set(x, 1)\n}".to_owned()),
        ("e066_view_state_misuse_3", "E066", "view v() {\n    stack {\n        state n: Int = 0\n        text(\"x\")\n    }\n}".to_owned()),
        ("e067_a_file_is_chosen_from_a_view_1", "E067", with_c("action a(c: C) {\n    file.save(f, name: \"c.md\")\n}")),
        ("e067_a_file_is_chosen_from_a_view_2", "E067", with_c("fn f(c: C) -> Action {\n    file.choose(a(c))\n}")),
        ("e067_a_file_is_chosen_from_a_view_3", "E026", with_c("view e(c: C) {\n    button(\"x\", on: file.copy(\"a\"))\n}")),
        ("e060_unknown_ui_name", "E060", "view v() {\n    nothing_here\n}".to_owned()),
        ("e061_not_a_view", "E061", "fn g() -> Int {\n    return 1\n}\nview v() {\n    g()\n}".to_owned()),
        ("e062_bind_target", "E062", with_c("view v(c: C) {\n    input(bind: c.items)\n}")),
        ("e062_bind_read_only_field", "E062", "type C {\n    done: Bool (readonly) = false\n}\nview v(c: C) {\n    checkbox(bind: c.done)\n}".to_owned()),
        ("e063_unknown_property_1", "E063", "view v() {\n    text(\"x\", nope: 2)\n}".to_owned()),
        ("e063_unknown_property_2", "E063", "enum Size {\n    small\n    large\n}\ntype S {\n    size: Size\n}\nview v(s: S) {\n    ui.EnumField(bind: s.size) {\n        ui.EnumOption(\"Small\", name: \"small\")\n    }\n}".to_owned()),
        ("e070_pinned_references", "E070", with_c("fn f() -> C {\n    return @t.x.C:abc@v1\n}")),
        ("e071_unknown_reference_type", "E071", "fn f() -> Int {\n    let a = @nope.Zed:1\n    return 1\n}".to_owned()),
        ("e153_a_field_named_like_a_record_member", "E153", "type Run {\n    id: Text\n}\n".to_owned()),
    ];
    let missed: Vec<String> = cases
        .iter()
        .filter_map(|(case, code, body)| {
            let got = codes(body);
            (!got.iter().any(|c| c == code))
                .then(|| format!("{case}: expected {code} for:\n{body}\ngot {got:?}"))
        })
        .collect();
    assert!(missed.is_empty(), "{}", missed.join("\n\n"));
}

/// Each error code a package that imports Todo makes.
#[test]
fn each_error_code_is_reported_against_an_imported_package() {
    let cases: Vec<(&str, &str, String)> = vec![(
        "e045_mutating_a_foreign_type",
        "E045",
        "use so.tilo.todo as todo\naction a(l: todo.TodoList) {\n    l.name = \"x\"\n}".to_owned(),
    )];
    let missed: Vec<String> = cases
        .iter()
        .filter_map(|(case, code, body)| {
            let got = with_todo(body);
            (!got.iter().any(|c| c == code))
                .then(|| format!("{case}: expected {code} for:\n{body}\ngot {got:?}"))
        })
        .collect();
    assert!(missed.is_empty(), "{}", missed.join("\n\n"));
}

/// A control binds a read-only field only where an action settles it: without one the view does
/// not compile, and the action that settles it makes the binding work.
#[test]
fn a_read_only_field_binds_only_through_an_action_that_settles_it() {
    let field = "type C {\n    done: Bool (readonly) = false\n}\n";
    let tied = format!("{field}view v(c: C) {{\n    checkbox(bind: c.done)\n}}");
    assert!(
        codes(&tied).contains(&"E062".to_owned()),
        "no action settles `done`, so a control cannot bind it"
    );
    let settled = format!(
        "{field}action flip(c: C, value: Bool = false) (settles: c.done) {{\n    c.done = value\n}}\nview v(c: C) {{\n    checkbox(bind: c.done)\n}}"
    );
    assert!(
        !codes(&settled).contains(&"E062".to_owned()),
        "the action that settles it runs the binding: {:?}",
        codes(&settled)
    );
}
