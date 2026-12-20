//! The Sheets app (`apps/tl/sheets`) end to end: a workbook whose formulas are computed, cells
//! filled down and right, charts added and edited, comments answered and their replies taken
//! away, and the window a person works in.

#[cfg(test)]
mod cases {
    use std::collections::BTreeMap;

    use crate::common::*;
    use tilolang_runtime::rich::RichValue;
    use tilolang_runtime::{EnumValue, InvokeOutcome, ResourceRef, Runtime, Value};

    const SOURCE: &str = concat!(
        include_str!("../../../../apps/tl/sheets/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/sheets/views.tl"),
    );

    /// The workspace package, as far as this app needs it: its `use` of the people a workspace
    /// has. A stand-in carries the name the import names.
    const WORKSPACE: &str = r#"app tilo.workspace "Workspace"

/// One person of the workspace.
type Member {
    name: Text
}

/// The workspace's members, as its apps read them.
type Members {
    people: Collection<Member>
}

root members: Members

default view members_page for Members

row view member_row for Member

view members_page(m: Members) {
    ui.Text(m.people.len().to_text())
}

view member_row(p: Member) {
    ui.ListRow(title: p.name)
}
"#;

    struct Sheets {
        rt: Runtime,
        app: App,
        book: ResourceRef,
    }

    impl Sheets {
        fn new() -> Self {
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            rt.set_clock(|| "2026-11-24T09:00:00Z".to_owned());
            let workspace = App::compile(WORKSPACE, &[]);
            workspace.load(&rt);
            let app = App::compile(SOURCE, &[workspace.meta().clone()]);
            app.load(&rt);
            let book = rt.create_root("Workbook").unwrap();
            let sheets = Self { rt, app, book };
            sheets.one("start", vec![Value::resource(&sheets.book)]);
            sheets
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .unwrap_or_else(|error| panic!("{action}: {error:?}"))
        }

        fn one(&self, action: &str, args: Vec<Value>) {
            self.call(action, args);
        }

        fn words(text: &str) -> Value {
            Value::Rich(RichValue::from_text(text))
        }

        /// The chart kind `name` (`ChartKind.column` or `ChartKind.line`), as a value.
        fn kind(&self, name: &str) -> Value {
            let ids = &self.app.compiled.ids;
            Value::Enum(EnumValue {
                ty: ids.get("ChartKind").unwrap().to_owned(),
                variant: ids.get(name).unwrap().to_owned(),
                fields: BTreeMap::new(),
            })
        }

        /// The workbook's first sheet, as the resource its actions take.
        fn sheet(&self) -> ResourceRef {
            let sheets = self.rt.read(&self.book, "sheets").unwrap();
            let projected = self.rt.project(&sheets);
            let id = projected["items"][0]["id"].as_str().unwrap();
            let ty = self
                .app
                .meta()
                .types
                .iter()
                .find(|t| t.name == "Sheet")
                .unwrap()
                .id
                .clone();
            ResourceRef::parse_id(id, ty).unwrap()
        }

        fn write(&self, cells: &[(&str, &str)]) {
            let refs: Vec<Value> = cells
                .iter()
                .map(|(reference, _)| Value::text(*reference))
                .collect();
            let inputs: Vec<Value> = cells.iter().map(|(_, input)| Value::text(*input)).collect();
            self.one(
                "write_cells",
                vec![
                    Value::resource(&self.book),
                    Value::text("Sheet1"),
                    Value::List(refs),
                    Value::List(inputs),
                ],
            );
        }

        fn read(&self, range: &str) -> Vec<String> {
            self.read_with(range, false)
        }

        /// What the cells in `range` read, as their inputs when `formulas`.
        fn read_with(&self, range: &str, formulas: bool) -> Vec<String> {
            let mut args = vec![
                Value::resource(&self.book),
                Value::text("Sheet1"),
                Value::text(range),
            ];
            if formulas {
                args.push(Value::Bool(true));
            }
            let outcome = self.call("read_cells", args);
            let InvokeOutcome::Done(Value::List(items)) = outcome else {
                panic!("read_cells answers a list: {outcome:?}");
            };
            items
                .iter()
                .map(|item| match item {
                    Value::Text(text) => text.clone(),
                    // The action answers each cell with its reference and what it reads.
                    Value::Tuple(pair) => match pair.last() {
                        Some(Value::Text(text)) => text.clone(),
                        other => panic!("a cell reads {other:?}"),
                    },
                    other => panic!("a cell reads {other:?}"),
                })
                .collect()
        }

        fn cell(&self, reference: &str) -> String {
            match self.rt.read(&self.sheet(), "cells").unwrap() {
                Value::List(entries) => entries
                    .into_iter()
                    .find_map(|entry| match entry {
                        Value::Tuple(pair) => match (pair.first(), pair.get(1)) {
                            (Some(Value::Text(key)), Some(value)) if key == reference => {
                                match value {
                                    Value::Text(text) => Some(text.clone()),
                                    other => panic!("{reference} reads {other:?}"),
                                }
                            }
                            _ => None,
                        },
                        other => panic!("a cell reads {other:?}"),
                    })
                    .unwrap_or_default(),
                other => panic!("cells read {other:?}"),
            }
        }

        fn count(&self, at: &ResourceRef, field: &str) -> usize {
            let held = self.rt.read(at, field).unwrap();
            usize::try_from(self.rt.project(&held)["count"].as_u64().unwrap_or(0)).unwrap_or(0)
        }
    }

    #[test]
    fn cell_batch_rejects_invalid_addresses_before_any_change() {
        let sheets = Sheets::new();
        let book = Value::resource(&sheets.book);
        let other =
            returned_ref(sheets.call("new_sheet", vec![book.clone(), Value::text("Reserve")]));
        sheets.one(
            "write_cells",
            vec![
                book.clone(),
                Value::text("Reserve"),
                Value::List(vec![Value::text("A1")]),
                Value::List(vec![Value::text("19")]),
            ],
        );
        sheets.write(&[("A1", "25%"), ("B1", "=1+2")]);
        sheets.one(
            "toggle_bold",
            vec![
                book.clone(),
                Value::resource(&sheets.sheet()),
                Value::text("A1"),
            ],
        );
        let snapshot = || {
            let mut fields = Vec::new();
            for sheet in [&sheets.sheet(), &other] {
                for field in [
                    "name", "cells", "formats", "bold", "italic", "fills", "borders",
                ] {
                    fields.push(sheets.rt.read(sheet, field).unwrap());
                }
            }
            (fields, sheets.rt.history(&sheets.book.doc).unwrap())
        };
        let before = snapshot();
        for bad in [
            "not-a-cell",
            "A0",
            "A000",
            "A1:B2",
            "A1:A1",
            "AAAA1",
            "A4294967296",
            "1A",
            "A-1",
            "A１",
            "Å1",
        ] {
            let args = vec![
                book.clone(),
                Value::text("Sheet1"),
                Value::List(vec![Value::text("A1"), Value::text(bad)]),
                Value::List(vec![Value::text(""), Value::text("31%")]),
            ];
            let result = sheets
                .rt
                .invoke_action(&me(), (sheets.app.action("write_cells").as_str(), args));
            assert!(
                result.is_err_and(|e| format!("{e:?}").contains("one cell address")),
                "expected an address refusal for {bad}"
            );
            assert!(snapshot() == before, "mixed batch changed state");
        }
    }

    #[test]
    fn cell_batch_keeps_valid_spellings_and_formulas() {
        let sheets = Sheets::new();
        sheets.write(&[("A1", "3"), ("A2", "4"), ("B1", "=SUM(A1:A2)")]);
        assert_eq!(sheets.read("A1:B2"), ["3", "7", "4", ""]);
        assert_eq!(sheets.read_with("B1", true), ["=SUM(A1:A2)"]);
        sheets.write(&[("", "ignored"), ("A2", "")]);
        assert_eq!(sheets.cell("A1"), "3");
        assert_eq!(sheets.cell("A2"), "");
        for reference in ["a3", "$C$2", "D$03", " $e4 ", "XFD1048576", "ZZZ4294967295"] {
            sheets.write(&[(reference, "8")]);
            assert_eq!(sheets.cell(reference), "8");
        }
    }

    #[test]
    fn cell_batch_keeps_positional_inputs_and_original_keys() {
        let sheets = Sheets::new();
        sheets.write(&[("A1", "1"), ("A1", "2"), ("a1", "3"), ("$A$1", "4")]);
        assert_eq!(sheets.cell("A1"), "2");
        assert_eq!(sheets.cell("a1"), "3");
        assert_eq!(sheets.cell("$A$1"), "4");
        let before = sheets.rt.history(&sheets.book.doc).unwrap();
        sheets.write(&[("", "5"), ("", "")]);
        assert!(
            sheets.rt.history(&sheets.book.doc).unwrap() == before,
            "empty cell placeholders must leave history unchanged"
        );
        for inputs in [vec![], vec![Value::text("6"), Value::text("7")]] {
            let expected = if inputs.is_empty() { "" } else { "6" };
            sheets.one(
                "write_cells",
                vec![
                    Value::resource(&sheets.book),
                    Value::text("Sheet1"),
                    Value::List(vec![Value::text("A1")]),
                    Value::List(inputs),
                ],
            );
            assert_eq!(sheets.cell("A1"), expected);
            assert_eq!(sheets.cell("a1"), "3");
        }
    }

    #[test]
    fn cell_batch_refusal_uses_the_workbook_actions_words() {
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        let workspace = App::compile(WORKSPACE, &[]);
        workspace.load(&rt);
        let mut imports = vec![workspace.meta().clone()];
        let platform = platform_named(SOURCE, &imports);
        imports.extend(platform.iter().cloned());
        let ids = tilolang::IdsLock::parse(include_str!("../../../../apps/tl/sheets/app.ids"))
            .expect("Sheets ids");
        let compiled = tilolang::compile_package(SOURCE, &ids, &imports).unwrap();
        let app = App { compiled, platform };
        app.load(&rt);
        let book = rt.create_root("Workbook").unwrap();
        let sheets = Sheets { rt, app, book };
        sheets.one("start", vec![Value::resource(&sheets.book)]);
        let source = tilolang::messages::source_catalogue(sheets.app.meta());
        let german = include_str!("../../../../apps/tl/sheets/locales/de-DE.ftl");
        let key = "d-rpgrbjdp.w-could-not-verify-every-cell-address";
        let before = sheets.rt.history(&sheets.book.doc).unwrap();
        for (locale, catalogue, expected) in [
            (
                "en-US",
                source.as_str(),
                "Could not verify every cell address. Use one cell address per entry, such as A1 or B2",
            ),
            (
                "de-DE",
                german,
                "Nicht alle Zelladressen konnten geprüft werden. Verwende pro Eintrag eine Zelladresse wie A1 oder B2",
            ),
        ] {
            assert!(
                tilolang::messages::one_line_words(catalogue)
                    .contains(&(key.to_owned(), expected.to_owned()))
            );
            let english = tilolang::messages::module_catalogue(&source);
            let translated = tilolang::messages::module_catalogue(german);
            tilo_ui_base::i18n::I18nManager::install(
                "en-US",
                locale,
                &[("en-US", &english), ("de-DE", &translated)],
            )
            .expect("Sheets words");
            sheets.rt.set_words(ToolkitWords);
            let args = vec![
                Value::resource(&sheets.book),
                Value::text("Sheet1"),
                Value::List(vec![Value::text("A0")]),
                Value::List(vec![Value::text("9")]),
            ];
            let result = sheets
                .rt
                .invoke_action(&me(), (sheets.app.action("write_cells").as_str(), args));
            assert!(result.is_err_and(|e| format!("{e:?}").contains(expected)));
            assert!(
                sheets.rt.history(&sheets.book.doc).unwrap() == before,
                "the address refusal must leave history unchanged in either language"
            );
        }
    }

    fn workbook_part<'a>(
        tree: &'a tilolang_runtime::UiNode,
        name: &str,
    ) -> &'a tilolang_runtime::UiNode {
        of_kind(tree, "ui.NavShell")
            .into_iter()
            .next()
            .expect("the workbook's window shell")
            .children
            .iter()
            .find(|child| {
                child.kind == "part" && child.props.get("name") == Some(&Value::text(name))
            })
            .unwrap_or_else(|| panic!("no {name} in the workbook:\n{}", dump(tree)))
    }

    fn name_box(tree: &tilolang_runtime::UiNode) -> &tilolang_runtime::UiNode {
        of_kind(workbook_part(tree, "content"), "ui.TextInput")
            .into_iter()
            .find(|field| field.props.get("placeholder") == Some(&Value::text("A1")))
            .expect("the name box above the grid")
    }

    fn assert_name_box_at_rest(tree: &tilolang_runtime::UiNode) {
        let _ = name_box(tree);
        assert!(
            of_kind(workbook_part(tree, "content"), "ui.TextInput")
                .iter()
                .all(|field| !field.props.contains_key("autofocus")),
            "no entry should take the keyboard:\n{}",
            dump(tree)
        );
    }

    tilo_test_env::scenario! {
        fn e2e_sheets_1;

        phase formulas_are_computed_across_the_cells_they_name;
        {
            let sheets = Sheets::new();
            sheets.write(&[("A1", "2"), ("A2", "3"), ("A3", "=SUM(A1:A2)")]);
            assert_eq!(sheets.read("A1:A3"), ["2", "3", "5"]);
            assert_eq!(sheets.cell("A3"), "=SUM(A1:A2)", "the formula is kept");
        }

        phase reads_follow_references_across_tabs_and_renames;
        {
            let sheets = Sheets::new();
            let book = Value::resource(&sheets.book);
            let costs = returned_ref(sheets.call(
                "new_sheet",
                vec![book.clone(), Value::text("Supply costs")],
            ));
            sheets.one(
                "write_cells",
                vec![
                    book.clone(),
                    Value::text("Supply costs"),
                    Value::List(vec![Value::text("A1")]),
                    Value::List(vec![Value::text("42")]),
                ],
            );
            sheets.write(&[("A1", "='Supply costs'!A1"), ("B1", "=Missing!A1"), ("C1", "8")]);
            assert_eq!(sheets.read("A1:C1"), ["42", "#REF!", "8"]);
            assert_eq!(sheets.read_with("A1", true), ["='Supply costs'!A1"]);

            sheets.one(
                "rename_sheet",
                vec![book, Value::resource(&costs), Value::text("Budget")],
            );
            assert_eq!(sheets.read_with("A1", true), ["=Budget!A1"]);
            assert_eq!(sheets.read("A1:C1"), ["42", "#REF!", "8"]);
        }

        phase filling_down_copies_the_first_row_under_it;
        {
            let sheets = Sheets::new();
            sheets.write(&[("A1", "10"), ("B1", "20")]);
            sheets.one(
                "fill_down",
                vec![
                    Value::resource(&sheets.book),
                    Value::resource(&sheets.sheet()),
                    Value::text("A1:B2"),
                ],
            );
            assert_eq!(sheets.cell("A2"), "10");
            assert_eq!(sheets.cell("B2"), "20");
        }

        phase filling_right_copies_the_first_column_beside_it;
        {
            let sheets = Sheets::new();
            sheets.write(&[("A1", "1"), ("A2", "2")]);
            sheets.one(
                "fill_right",
                vec![
                    Value::resource(&sheets.book),
                    Value::resource(&sheets.sheet()),
                    Value::text("A1:C2"),
                ],
            );
            assert_eq!(sheets.cell("B1"), "1");
            assert_eq!(sheets.cell("C1"), "1");
            assert_eq!(sheets.cell("B2"), "2");
        }

        phase a_chart_is_added_edited_and_deleted;
        {
            let sheets = Sheets::new();
            sheets.write(&[("A1", "1"), ("A2", "4")]);
            let chart = returned_ref(sheets.call(
                "add_chart",
                vec![
                    Value::resource(&sheets.sheet()),
                    Value::text("A1:A2"),
                    sheets.kind("ChartKind.column"),
                    Value::text("Sales"),
                ],
            ));
            assert_eq!(sheets.count(&sheets.sheet(), "charts"), 1);

            let kind = sheets.kind("ChartKind.line");
            sheets.one(
                "edit_chart",
                vec![
                    Value::resource(&chart),
                    Value::text("Revenue"),
                    Value::Opt(Some(Box::new(kind))),
                    Value::text("A1:A2"),
                ],
            );
            match sheets.rt.read(&chart, "title").unwrap() {
                Value::Text(title) => assert_eq!(title, "Revenue"),
                other => panic!("the chart's title reads {other:?}"),
            }

            sheets.one(
                "delete_chart",
                vec![Value::resource(&sheets.sheet()), Value::resource(&chart)],
            );
            assert_eq!(sheets.count(&sheets.sheet(), "charts"), 0);
        }

        phase a_comment_is_answered_and_its_reply_is_taken_away;
        {
            let sheets = Sheets::new();
            let comment = returned_ref(sheets.call(
                "comment",
                vec![
                    Value::resource(&sheets.book),
                    Value::text("Sheet1"),
                    Value::text("A1"),
                    Sheets::words("Is this the total?"),
                ],
            ));
            let reply = returned_ref(sheets.call(
                "reply",
                vec![
                    Value::resource(&comment),
                    Sheets::words("Yes, for the quarter."),
                ],
            ));
            assert_eq!(sheets.count(&comment, "replies"), 1);

            sheets.one(
                "delete_reply",
                vec![Value::resource(&comment), Value::resource(&reply)],
            );
            assert_eq!(sheets.count(&comment, "replies"), 0);

            sheets.one(
                "resolve",
                vec![Value::resource(&comment), Value::Bool(true)],
            );
            match sheets.rt.read(&comment, "resolved").unwrap() {
                Value::Bool(resolved) => assert!(resolved),
                other => panic!("a comment's state reads {other:?}"),
            }
        }

        phase a_cell_shows_a_number_as_yes_or_no_when_it_is_formatted_so;
        {
            let sheets = Sheets::new();
            sheets.write(&[("A1", "1"), ("A2", "0")]);
            assert_eq!(sheets.read("A1:A2"), ["1", "0"], "as the numbers they are");
            sheets.one(
                "format_cells",
                vec![
                    Value::resource(&sheets.book),
                    Value::resource(&sheets.sheet()),
                    Value::text("A1:A2"),
                    Value::text("boolean"),
                ],
            );
            assert_eq!(
                sheets.read("A1:A2"),
                ["TRUE", "FALSE"],
                "the format is the cell's, and the value behind it does not change"
            );
            assert_eq!(sheets.read_with("A1:A2", true), ["1", "0"]);
        }

        phase the_window_opens_a_reference_entry_from_anywhere;
        {
            let sheets = Sheets::new();
            let mut window = sheets
                .rt
                .open_view(
                    &me(),
                    &sheets.app.view("workbook"),
                    vec![Value::resource(&sheets.book)],
                )
                .unwrap();
            let bar = workbook_part(window.tree(), "actions");
            assert_name_box_at_rest(window.tree());

            // The Format menu's Go to a cell, as the window's Ctrl+G presses it.
            let go = of_kind(bar, "ui.MenuItem")
                .into_iter()
                .find(|item| item.props.get("label") == Some(&Value::text("Go to a cell…")))
                .unwrap_or_else(|| panic!("the window offers Go to a cell:\n{}", dump(bar)))
                .key
                .clone();
            window.fire(&go, "choose").unwrap();
            window.poll_patches().unwrap();
            let field = name_box(window.tree());
            assert_eq!(field.props.get("autofocus"), Some(&Value::Bool(true)));
            let entry = field.key.clone();
            window
                .fire_with(&entry, "submit", Some(&Value::text("c7")))
                .unwrap();
            window.poll_patches().unwrap();
            assert_name_box_at_rest(window.tree());
            let grid = of_kind(window.tree(), "ui.Sheet")
                .into_iter()
                .next()
                .expect("the grid");
            let chosen = match grid.props.get("selection") {
                Some(Value::Text(at)) => at.clone(),
                Some(Value::Opt(Some(held))) => match &**held {
                    Value::Text(at) => at.clone(),
                    other => panic!("the grid's selection reads {other:?}"),
                },
                other => panic!("the grid's selection reads {other:?}"),
            };
            assert_eq!(
                chosen, "C7",
                "the grid stands on the reference the person typed"
            );
        }

        phase the_window_shows_the_grid_the_bar_and_the_tabs;
        {
            let sheets = Sheets::new();
            let mut window = sheets
                .rt
                .open_view(
                    &me(),
                    &sheets.app.view("workbook"),
                    vec![Value::resource(&sheets.book)],
                )
                .unwrap();
            let tree = window.tree();
            let shown = crate::common::dump(tree);
            for expected in ["Sheet1", "Add sheet"] {
                assert!(shown.contains(expected), "no {expected} in\n{shown}");
            }
            let bar = workbook_part(tree, "actions");
            assert!(button_key_opt(bar, "AutoSum").is_some(), "{}", dump(bar));
            let formula = of_kind(workbook_part(tree, "content"), "ui.TextInput")
                .into_iter()
                .find(|field| {
                    field.props.get("placeholder")
                        == Some(&Value::text("Value or formula (start with =)"))
                })
                .expect("the formula input above the grid")
                .key
                .clone();
            let input = Value::text("=SUM(3,4)");
            window.edit(&formula, &input).unwrap();
            window.poll_patches().unwrap();
            window.fire_with(&formula, "submit", Some(&input)).unwrap();
            window.poll_patches().unwrap();
            assert_eq!(sheets.cell("A1"), "=SUM(3,4)");
            assert_eq!(sheets.read("A1"), ["7"]);
        }
    }

    #[cfg(target_os = "linux")]
    mod input {
        use super::*;
        use ui::headless::Driver;

        fn center(window: &Driver, label: &str) -> (f64, f64) {
            let bounds = window
                .a11y_nodes()
                .into_iter()
                .find(|(_, node)| node.label() == Some(label) && !node.is_hidden())
                .and_then(|(_, node)| node.bounds())
                .unwrap_or_else(|| panic!("missing {label}"));
            (bounds.x0.midpoint(bounds.x1), bounds.y0.midpoint(bounds.y1))
        }

        fn click(window: &mut Driver, label: &str) {
            let (x, y) = center(window, label);
            window.click_at(x, y);
        }

        fn focused(window: &Driver, label: &str) {
            let node = window.focused_access_node().expect("keyboard focus");
            assert_eq!(node.name.as_deref(), Some(label));
        }

        fn drag_past_edge(window: &mut Driver) {
            let (x, y) = center(window, "A2");
            let (end_x, end_y) = center(window, "B4");
            let (_, above) = center(window, "Value or formula (start with =)");
            window.press_and_hold_at(x, y);
            window.hover_at(end_x, end_y);
            window.hover_at(end_x, above);
            window.release_here();
            window.hover_at(x, y);
            assert!(
                drawn_names(window).contains(&("Sheet1".into(), Some("Active cell B4".into())))
            );
        }

        fn assert_reopened(host: &tilolang_tilo::host::Host) {
            let book = host.root_of("so.tilo.sheets").unwrap();
            let meta = host.package("so.tilo.sheets").unwrap().meta;
            let view = meta.views.iter().find(|v| v.name == "workbook").unwrap();
            let reopened = host
                .runtime()
                .open_view(&ada(), &view.id, vec![Value::resource(&book)])
                .unwrap();
            let grid = of_kind(reopened.tree(), "ui.Sheet")[0];
            let Some(Value::List(cells)) = grid.props.get("cells") else {
                panic!("missing rendered cells")
            };
            for (reference, result) in [("A2", "42"), ("C7", "43")] {
                assert!(
                    cells.iter().any(|cell| matches!(cell, Value::Enum(item)
                if item.fields.values().any(|v| v.as_text() == Some(reference))
                && item.fields.values().any(|v| v.as_text() == Some(result)))),
                    "{cells:?}"
                );
            }
            let Value::List(tabs) = host.runtime().read(&book, "sheets").unwrap() else {
                panic!("missing sheets")
            };
            let sheet = crate::fixtures::target(&tabs[0]);
            let Value::List(entries) = host.runtime().read(&sheet, "cells").unwrap() else {
                panic!("missing cells")
            };
            assert_eq!(entries.len(), 2);
            for (at, input) in [("A2", "42"), ("C7", "=A2+1")] {
                assert!(entries.iter().any(|entry| matches!(entry, Value::Tuple(pair) if pair.as_slice() == [Value::text(at), Value::text(input)])));
            }
        }

        #[test]
        fn go_to_and_formula_input_keep_the_grid_from_editing_the_wrong_cell() {
            let (mut app, mut window) = opened_window(
                "so.tilo.sheets",
                |host| {
                    host.load_builtin(SOURCE, include_str!("../../../../apps/tl/sheets/app.ids"))
                        .unwrap();
                    0
                },
                (1280, 800),
            );
            window.send(&ui::winit::event::WindowEvent::Focused(true));
            window.present_in_window_bar();
            window.host_window_controls();
            let mut settle = |window: &mut Driver| exchange_driver(&mut app, window, 24);
            settle(&mut window);

            drag_past_edge(&mut window);
            settle(&mut window);
            click(&mut window, "A2");
            settle(&mut window);
            focused(&window, "Sheet1");
            window.type_text("42");
            window.key("Enter");
            settle(&mut window);
            assert!(drawn_names(&window).contains(&("A2".into(), Some("42".into()))));

            window.key("Ctrl+G");
            settle(&mut window);
            focused(&window, "A1");
            window.type_text("b4");
            settle(&mut window);
            focused(&window, "A1");
            assert!(
                drawn_names(&window).contains(&("Sheet1".into(), Some("Active cell A3".into())))
            );
            window.key("Escape");
            settle(&mut window);
            assert!(
                drawn_names(&window).contains(&("Sheet1".into(), Some("Active cell A3".into())))
            );

            window.key("Ctrl+G");
            settle(&mut window);
            focused(&window, "A1");
            window.key("Ctrl+A");
            window.type_text("c7");
            settle(&mut window);
            window.key("Enter");
            settle(&mut window);
            assert!(
                drawn_names(&window).contains(&("Sheet1".into(), Some("Active cell C7".into())))
            );

            click(&mut window, "Format");
            settle(&mut window);
            click(&mut window, "Go to a cell…");
            settle(&mut window);
            focused(&window, "A1");
            window.type_text("b4");
            window.key("Enter");
            settle(&mut window);
            assert!(
                drawn_names(&window).contains(&("Sheet1".into(), Some("Active cell B4".into())))
            );
            window.key("Ctrl+G");
            settle(&mut window);
            window.type_text("c7");
            window.key("Enter");
            settle(&mut window);
            assert!(
                drawn_names(&window).contains(&("Sheet1".into(), Some("Active cell C7".into())))
            );

            let formula = "Value or formula (start with =)";
            click(&mut window, formula);
            settle(&mut window);
            focused(&window, formula);
            window.type_text("=A2+1");
            settle(&mut window);
            window.key("Enter");
            settle(&mut window);
            let shown = drawn_names(&window);
            assert!(shown.contains(&("C7".into(), Some("43".into()))));
            assert!(shown.contains(&("A2".into(), Some("42".into()))));
            for cell in ["A1", "A3", "B4", "C8"] {
                assert!(
                    shown.contains(&(cell.into(), None)),
                    "{cell} should be empty"
                );
            }

            assert_reopened(&app.host().unwrap());
        }
    }
}
