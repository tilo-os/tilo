//! The calculator app (`apps/tl/calculator/app.tl`) end to end: its arithmetic and scientific
//! functions through its actions, and its calculator, conversion and graph windows through its
//! views.

#[cfg(test)]
mod cases {
    use crate::common::*;
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, UiNode, Value, ViewInstance};

    const SOURCE: &str = include_str!("../../../../apps/tl/calculator/app.tl");

    /// The calculator, compiled once for every phase: each phase starts from a fresh runtime, not
    /// a fresh compile. `built` caches a directory's compile but reads the apps beside it, and the
    /// platform's packages, on every call; compiling the one source here is cheaper.
    fn calculator() -> App {
        static COMPILED: std::sync::OnceLock<App> = std::sync::OnceLock::new();
        COMPILED.get_or_init(|| App::compile(SOURCE, &[])).clone()
    }

    struct Calc {
        rt: Runtime,
        app: App,
        root: ResourceRef,
    }

    impl Calc {
        fn new() -> Self {
            let app = calculator();
            let authority = TestAuthority::new();
            let rt = Runtime::new(ResourceStore::in_memory(), authority.clone()).unwrap();
            authority.trust(&app.load(&rt));
            // A press of the window's copy button reaches the person's selection, which the
            // policy allows for the app it is written in.
            authority.grant_outside(&app.action("copy_text"));
            let root = rt.create_root("Calculator").unwrap();
            Self { rt, app, root }
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap()
        }

        /// Works `expr` out and answers what it came to, as the record keeps it, or why the
        /// calculator refused it.
        fn calculate(&self, expr: &str) -> Result<String, String> {
            self.work_out(expr, false)
        }

        /// The same, in degrees where `degrees`.
        fn work_out(&self, expr: &str, degrees: bool) -> Result<String, String> {
            let done = self.rt.invoke_action(
                &me(),
                (
                    self.app.action("calculate").as_str(),
                    vec![
                        Value::resource(&self.root),
                        Value::text(expr),
                        Value::Bool(degrees),
                    ],
                ),
            );
            let done = match done {
                Ok(done) => done,
                Err(refused) => return Err(refused.to_string()),
            };
            match &done {
                InvokeOutcome::Done(Value::Ref(_)) => {}
                other => return Err(format!("{other:?}")),
            }
            let kept = returned_ref(done);
            match self.rt.read(&kept, "result").unwrap() {
                Value::Text(said) => Ok(said),
                other => Err(format!("result reads {other:?}")),
            }
        }

        /// Works `expr` out and answers the calculation it kept.
        fn work_out_ref(&self, expr: &str) -> ResourceRef {
            let done = self.call(
                "calculate",
                vec![Value::resource(&self.root), Value::text(expr)],
            );
            match &done {
                InvokeOutcome::Done(Value::Ref(_)) => returned_ref(done),
                other => panic!("{expr}: {other:?}"),
            }
        }

        fn worked_out(&self, expr: &str) -> String {
            self.calculate(expr)
                .unwrap_or_else(|refused| panic!("{expr}: refused: {refused}"))
        }

        fn add_curve(&self, formula: &str) -> ResourceRef {
            returned_ref(self.call(
                "add_curve",
                vec![Value::resource(&self.root), Value::text(formula)],
            ))
        }

        fn add_surface(&self, formula: &str) -> ResourceRef {
            returned_ref(self.call(
                "add_surface",
                vec![Value::resource(&self.root), Value::text(formula)],
            ))
        }

        /// The app's mode, as a person picks it from the window's modes: the tab that chooses it,
        /// which its key answers too.
        fn choose_mode(&self, mode: i64) {
            let mut view = self.window();
            let modes = modes_key(&view);
            view.fire_with(&modes, "change", Some(&Value::Int(mode)))
                .unwrap();
            view.poll_patches().unwrap();
        }

        /// The quantity a person picks from the conversion window's segments.
        fn press_segment(&self, label: &str) {
            let mut view = self.window();
            let segment = of_kind(view.tree(), "ui.Segment")
                .into_iter()
                .find(|s| s.props.get("label").and_then(Value::as_text) == Some(label))
                .unwrap_or_else(|| panic!("no `{label}` segment:\n{}", dump(view.tree())))
                .key
                .clone();
            view.fire(&segment, "press").unwrap();
            view.poll_patches().unwrap();
        }

        /// The calculator's window, every row of its lists built.
        fn window(&self) -> ViewInstance {
            let mut window = self.views("calculator", Value::resource(&self.root));
            // A desktop's calculator pane: wide enough that the functions and the keypad stand
            // side by side, as they do in a window rather than a phone's one pad behind a switch.
            // Every boundary the window measures for the view reads it, the keypad's own included.
            window.poll_patches().unwrap();
            let wide = tilolang_runtime::Space::from_rem(90.0, 40.0);
            window.set_space("", wide);
            for reader in window.space_readers() {
                window.set_space(&reader, wide);
            }
            window.poll_patches().unwrap();
            window
        }

        /// A past calculation opened.
        fn opened(&self, calculation: &ResourceRef) -> ViewInstance {
            self.views("calculation", Value::resource(calculation))
        }

        fn views(&self, view: &str, on: Value) -> ViewInstance {
            let mut window = self
                .rt
                .open_view(&me(), &self.app.view(view), vec![on])
                .unwrap_or_else(|e| panic!("{view}: {e}"));
            window.set_lazy_rows(false).unwrap();
            window
        }
    }

    /// Every button of the window, by the words it shows.
    /// The window's modes: the tabs that choose what it shows.
    fn modes_node(view: &ViewInstance) -> UiNode {
        of_kind(view.tree(), "ui.ViewTabs")
            .into_iter()
            .find(|tabs| tabs.props.get("label").and_then(Value::as_text) == Some("Mode"))
            .unwrap_or_else(|| panic!("no modes:\n{}", dump(view.tree())))
            .clone()
    }

    /// The node key of the window's modes.
    fn modes_key(view: &ViewInstance) -> String {
        modes_node(view).key
    }

    fn buttons(tree: &UiNode) -> Vec<String> {
        of_kind(tree, "ui.Button")
            .iter()
            .filter_map(|b| b.props.get("label").and_then(Value::as_text))
            .map(str::to_owned)
            .collect()
    }

    /// Every text of the window.
    fn texts(tree: &UiNode) -> Vec<String> {
        of_kind(tree, "ui.Text")
            .iter()
            .filter_map(|t| t.props.get("value").and_then(Value::as_text))
            .map(str::to_owned)
            .collect()
    }

    /// The shapes of the window's drawing.
    fn drawn(tree: &UiNode) -> Vec<&UiNode> {
        of_kind(tree, "ui.Drawing")
    }

    /// The cells of the window's surfaces: one shape gathers them all, nine numbers each, so
    /// the floor's lines beside it are no cells.
    fn mesh_cells(drawing: &UiNode) -> usize {
        match drawing.props.get("shapes") {
            Some(Value::List(shapes)) => shapes
                .iter()
                .filter_map(|shape| match shape {
                    Value::Enum(case) if case.variant == "mesh" => match case.fields.get("cells") {
                        Some(Value::List(cells)) => Some(cells.len() / 9),
                        _ => None,
                    },
                    _ => None,
                })
                .sum(),
            other => panic!("a drawing holds shapes, not {other:?}"),
        }
    }

    /// The texts a drawing sets in its own shapes: the graph's corner numbers.
    fn shape_texts(drawing: &UiNode) -> Vec<String> {
        match drawing.props.get("shapes") {
            Some(Value::List(shapes)) => shapes
                .iter()
                .filter_map(|shape| match shape {
                    Value::Enum(case) if case.variant == "text" => case
                        .fields
                        .get("text")
                        .and_then(Value::as_text)
                        .map(str::to_owned),
                    _ => None,
                })
                .collect(),
            other => panic!("a drawing holds shapes, not {other:?}"),
        }
    }

    fn shape_count(drawing: &UiNode) -> usize {
        match drawing.props.get("shapes") {
            Some(Value::List(shapes)) => shapes.len(),
            other => panic!("a drawing holds shapes, not {other:?}"),
        }
    }

    #[test]
    fn hours_to_minutes_recover_without_reinterpreting_commas() {
        let c = Calc::new();
        c.choose_mode(1);
        c.press_segment("Time");
        let mut view = c.window();
        for (caption, unit) in [("From", "h"), ("To", "min")] {
            let key = of_kind(view.tree(), "ui.Dropdown")
                .into_iter()
                .find(|n| n.props.get("caption") == Some(&Value::text(caption)))
                .unwrap()
                .key
                .clone();
            view.edit(&key, &Value::text(unit)).unwrap();
            view.poll_patches().unwrap();
        }
        let key = of_kind(view.tree(), "ui.TextInput")[0].key.clone();
        for amount in ["2,5", "2.5"] {
            view.edit(&key, &Value::text(amount)).unwrap();
            view.poll_patches().unwrap();
            let shown = texts(view.tree());
            assert_eq!(
                shown
                    .iter()
                    .any(|t| t == "Use a decimal point, for example 1.8"),
                amount == "2,5"
            );
            assert_eq!(
                shown.iter().any(|t| t == "2.5 h = 150 min"),
                amount == "2.5"
            );
        }
    }

    tilo_test_env::scenario! {
        fn the_calculator_works_out_values_and_draws_its_windows;

        phase arithmetic_keeps_its_order;
        {
            let c = Calc::new();
            assert_eq!(c.worked_out("12*(4+3)"), "84");
            assert_eq!(c.worked_out("10-3-2"), "5", "left to right");
            assert_eq!(c.worked_out("2+3*4"), "14");
            assert_eq!(c.worked_out("(2+3)*4"), "20");
            assert_eq!(c.worked_out("-2^2"), "-4", "a power before a leading minus");
            assert_eq!(c.worked_out("2^3^2"), "512", "a power from the right");
            assert_eq!(c.worked_out("2pi"), "6.2831853072", "implicit multiplication");
            assert_eq!(c.worked_out("50%"), "0.5");
            assert_eq!(c.worked_out("5!"), "120");
            assert_eq!(c.worked_out("1/4"), "0.25");
            assert_eq!(c.worked_out("0.1+0.2"), "0.3", "ten places, no float noise");
        }

        phase scientific_functions_answer_in_radians;
        {
            let c = Calc::new();
            assert_eq!(c.worked_out("sqrt(2)"), "1.4142135624");
            assert_eq!(c.worked_out("cbrt(27)"), "3");
            assert_eq!(c.worked_out("abs(-3)"), "3");
            assert_eq!(c.worked_out("floor(2.9)"), "2");
            assert_eq!(c.worked_out("ceil(2.1)"), "3");
            assert_eq!(c.worked_out("round(2.5)"), "3");
            assert_eq!(c.worked_out("trunc(-2.7)"), "-2");
            assert_eq!(c.worked_out("sign(-9)"), "-1");
            assert_eq!(c.worked_out("ln(e)"), "1");
            assert_eq!(c.worked_out("log10(1000)"), "3");
            assert_eq!(c.worked_out("log2(8)"), "3");
            assert_eq!(c.worked_out("log(2,1024)"), "10");
            assert_eq!(c.worked_out("exp(0)"), "1");
            assert_eq!(c.worked_out("sin(pi/6)"), "0.5");
            assert_eq!(c.worked_out("cos(0)"), "1");
            assert_eq!(c.worked_out("tan(0)"), "0");
            assert_eq!(c.worked_out("asin(1)"), "1.5707963268");
            assert_eq!(c.worked_out("sinh(0)"), "0");
            assert_eq!(c.worked_out("cosh(0)"), "1");
            assert_eq!(c.worked_out("tanh(0)"), "0");
            assert_eq!(c.worked_out("gamma(5)"), "24");
            assert_eq!(c.worked_out("fact(5)"), "120");
            assert_eq!(c.worked_out("pow(2,10)"), "1024");
            assert_eq!(c.worked_out("root(3,27)"), "3");
            assert_eq!(c.worked_out("hypot(3,4)"), "5");
            assert_eq!(c.worked_out("mod(7,3)"), "1");
            assert_eq!(c.worked_out("mod(-1,3)"), "2", "a remainder is never negative");
            assert_eq!(c.worked_out("min(3,8)"), "3");
            assert_eq!(c.worked_out("max(3,8)"), "8");
            assert_eq!(c.worked_out("min(3,8,5)"), "3", "a minimum takes any count");
            assert_eq!(c.worked_out("max(3,8,5)"), "8");
            assert_eq!(c.worked_out("asinh(0)"), "0");
            assert_eq!(c.worked_out("acosh(1)"), "0");
            assert_eq!(c.worked_out("atanh(0)"), "0");
            assert_eq!(c.worked_out("rad(180)"), "3.1415926536");
            assert_eq!(c.worked_out("deg(pi)"), "180");
            assert_eq!(c.worked_out("atan2(1,1)"), "0.7853981634");
        }

        phase degrees_work_the_trigonometric_functions_in_degrees;
        {
            let c = Calc::new();
            assert_eq!(c.work_out("sin(30)", true).unwrap(), "0.5");
            assert_eq!(c.work_out("cos(60)", true).unwrap(), "0.5");
            assert_eq!(c.work_out("asin(0.5)", true).unwrap(), "30");
            assert_eq!(c.work_out("sin(pi/6)", false).unwrap(), "0.5");
        }

        phase a_definite_integral_binds_the_expression_it_integrates;
        {
            let c = Calc::new();
            assert_eq!(c.worked_out("int(x^2,0,3)"), "9");
            assert_eq!(c.worked_out("int(sin(x),0,pi)"), "2");
            assert_eq!(c.worked_out("int(x^2,x,0,3)"), "9", "the variable may be named");
            assert_eq!(c.worked_out("int(y^2,y,0,3)"), "9", "either of the graphs' variables");
        }

        phase an_expression_with_no_value_is_refused_and_not_recorded;
        {
            let c = Calc::new();
            assert!(c.calculate("sqrt(").is_err());
            assert!(c.calculate("2+").is_err());
            assert!(c.calculate("").is_err());
            let view = c.window();
            assert!(
                of_kind(view.tree(), "ui.ListRow").is_empty(),
                "nothing is recorded:\n{}",
                dump(view.tree())
            );
        }

        phase the_window_draws_the_display_and_the_scientific_keypad;
        {
            let c = Calc::new();
            let view = c.window();
            let keys = buttons(view.tree());
            for key in ["7", "=", "sin", "cos", "tan", "ln", "log", "√", "^", "x²", "1/x", "!", "%", "π", "e", "AC", "M+", "ans", "00", "∫", "Γ", "ⁿ√", "eˣ", "sinh", "cosh", "tanh", "|x|", "mod"] {
                assert!(keys.iter().any(|k| k.as_str() == key), "{key} is offered: {keys:?}");
            }
            let fields = of_kind(view.tree(), "ui.TextInput");
            assert!(fields.iter().any(|f| f.props.get("placeholder").and_then(Value::as_text) == Some("Type a calculation")));
            assert!(fields.iter().any(|f| f.props.get("placeholder").and_then(Value::as_text) == Some("Result")));
        }

        phase the_window_answers_its_own_keys;
        {

            /// The keypad control showing `label`.
            fn button_key(view: &ViewInstance, label: &str) -> String {
                of_kind(view.tree(), "ui.Button")
                    .into_iter()
                    .find(|b| b.props.get("label").and_then(Value::as_text) == Some(label))
                    .unwrap_or_else(|| panic!("no `{label}` key:\n{}", dump(view.tree())))
                    .key
                    .clone()
            }

            /// The control showing `label`, and the key the window answers it on.
            fn keyed(view: &ViewInstance, kind: &str, label: &str) -> (String, String) {
                let node = of_kind(view.tree(), kind)
                    .into_iter()
                    .find(|n| n.props.get("label").and_then(Value::as_text) == Some(label))
                    .unwrap_or_else(|| panic!("no `{label}` {kind}:\n{}", dump(view.tree())));
                let key = node
                    .props
                    .get("key")
                    .and_then(Value::as_text)
                    .unwrap_or_else(|| panic!("`{label}` shows no key:\n{}", dump(view.tree())));
                (node.key.clone(), key.to_owned())
            }

            let c = Calc::new();
            let selection = Clipboard::default();
            c.rt.set_clipboard(selection.clone());
            // Every mode is a key on the tab that chooses it.
            let view = c.window();
            for (label, key) in [
                ("Calculator", "Ctrl+1"),
                ("Convert", "Ctrl+2"),
                ("2D graph", "Ctrl+3"),
                ("3D graph", "Ctrl+4"),
            ] {
                assert_eq!(
                    keyed(&view, "ui.Segment", label).1,
                    key,
                    "the {label} tab answers {key}"
                );
            }
            // Choosing the 2D tab, as its key does, draws the graph; the calculator's tab is back.
            // The modes report the tab chosen; a tab has no press of its own.
            let mut view = c.window();
            assert!(
                !of_kind(view.tree(), "ui.Segment")
                    .iter()
                    .any(|tab| tab.events.contains_key("press")),
                "a tab has no press of its own:\n{}",
                dump(view.tree())
            );
            let modes = modes_key(&view);
            view.fire_with(&modes, "change", Some(&Value::Int(2))).unwrap();
            view.poll_patches().unwrap();
            let graph = c.window();
            assert_eq!(drawn(graph.tree()).len(), 1, "the 2D tab opens the graph");
            let selected = modes_node(&graph).props.get("selected").cloned();
            assert!(
                matches!(&selected, Some(Value::Int(2)))
                    || selected == Some(Value::some(Value::Int(2))),
                "the modes show the 2D tab as the one chosen: {selected:?}"
            );
            let mut back = c.window();
            let modes = modes_key(&back);
            back.fire_with(&modes, "change", Some(&Value::Int(0))).unwrap();
            back.poll_patches().unwrap();
            let calc = c.window();
            assert!(
                buttons(calc.tree()).iter().any(|b| b == "7"),
                "the calculator's tab is the calculator:\n{}",
                dump(calc.tree())
            );
            // A person types 7*3 on the keypad: the copy controls answer Ctrl+C and
            // Ctrl+Shift+C, and AC answers Escape.
            let mut view = c.window();
            for label in ["7", "×", "3"] {
                let key = button_key(&view, label);
                view.fire(&key, "press").unwrap();
                view.poll_patches().unwrap();
            }
            assert!(
                of_kind(view.tree(), "ui.TextInput")
                    .iter()
                    .any(|f| f.props.get("text").and_then(Value::as_text) == Some("21")),
                "the display works the expression out:\n{}",
                dump(view.tree())
            );
            let (copy_result, result_key) = keyed(&view, "ui.Button", "Copy result");
            // A control's key is the shortcut its app declared, in that spelling; a press
            // answers it whatever case the keyboard reports.
            assert_eq!(result_key, "Ctrl+C");
            view.fire(&copy_result, "press").unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                selection.held(),
                Some(("text/plain".to_owned(), b"21".to_vec())),
                "the result's control copies the result"
            );
            selection.clear();
            let (copy_calculation, calculation_key) =
                keyed(&view, "ui.MenuItem", "Copy calculation");
            assert_eq!(calculation_key, "Ctrl+Shift+C");
            view.fire(&copy_calculation, "choose").unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                selection.held(),
                Some(("text/plain".to_owned(), b"7*3".to_vec())),
                "the expression's control copies the expression"
            );
            let (clear, clear_key) = keyed(&view, "ui.Button", "AC");
            assert_eq!(clear_key, "Escape", "AC answers Escape");
            view.fire(&clear, "press").unwrap();
            view.poll_patches().unwrap();
            let cleared = c.window();
            assert!(
                of_kind(cleared.tree(), "ui.TextInput")
                    .iter()
                    .all(|f| !matches!(
                        f.props.get("text").and_then(Value::as_text),
                        Some("21" | "7*3")
                    )),
                "AC clears the display:\n{}",
                dump(cleared.tree())
            );
        }

        phase the_window_offers_every_mode;
        {
            let c = Calc::new();
            let view = c.window();
            let segments = of_kind(view.tree(), "ui.Segment")
                .iter()
                .filter_map(|s| s.props.get("label").and_then(Value::as_text))
                .map(str::to_owned)
                .collect::<Vec<_>>();
            for mode in ["Calculator", "Convert", "2D graph", "3D graph"] {
                assert!(segments.iter().any(|m| m.as_str() == mode), "{mode} is offered: {segments:?}");
            }
        }

        phase a_past_calculation_opens_with_its_expression;
        {
            let c = Calc::new();
            let kept = c.work_out_ref("12*(4+3)");
            let opened = c.opened(&kept);
            // The display works the expression out again on the opened window.
            let fields = of_kind(opened.tree(), "ui.TextInput");
            assert!(
                fields.iter().any(|f| f.props.get("text").and_then(Value::as_text) == Some("84")),
                "the calculation stands on the display:\n{}",
                dump(opened.tree())
            );
        }

        phase copying_a_value_reaches_the_clipboard;
        {

            let c = Calc::new();
            let selection = Clipboard::default();
            c.rt.set_clipboard(selection.clone());
            c.worked_out("12*(4+3)");
            let copied = c.call("copy_text", vec![Value::text("84")]);
            assert!(matches!(copied, InvokeOutcome::Done(_)), "{copied:?}");
            let held = selection.held();
            assert_eq!(
                held,
                Some(("text/plain".to_owned(), b"84".to_vec())),
                "the result is on the selection"
            );
        }

        phase a_past_calculation_presses_back_into_the_editor;
        {
            let c = Calc::new();
            let kept = c.work_out_ref("12*(4+3)");
            c.worked_out("2+2");
            let mut view = c.window();
            let list = of_kind(view.tree(), "ui.VirtualList")
                .into_iter()
                .next()
                .unwrap_or_else(|| panic!("no history list:\n{}", dump(view.tree())))
                .key
                .clone();
            // Pressing the row puts its expression back on the display, in the same window.
            assert!(matches!(
                view.fire_with(&list, "activate", Some(&Value::resource(&kept))).unwrap(),
                InvokeOutcome::Done(_)
            ));
            // The window draws again, as the host's next turn draws it.
            view.poll_patches().unwrap();
            let fields = of_kind(view.tree(), "ui.TextInput");
            assert!(
                fields.iter().any(|f| f.props.get("text").and_then(Value::as_text) == Some("84")),
                "the recalled expression is worked out on the display:\n{}",
                dump(view.tree())
            );
        }

        phase the_calculations_are_listed_newest_first;
        {
            let c = Calc::new();
            c.worked_out("1+1");
            c.worked_out("2+2");
            c.worked_out("3+3");
            let view = c.window();
            let rows = of_kind(view.tree(), "ui.ListRow")
                .iter()
                .filter_map(|r| r.props.get("title").and_then(Value::as_text))
                .map(str::to_owned)
                .collect::<Vec<_>>();
            assert_eq!(rows, ["3+3", "2+2", "1+1"], "newest first");
        }

        phase a_second_window_lists_the_first_windows_calculations;
        {
            let c = Calc::new();
            c.calculate("6*7").unwrap();
            // The record is the workspace's: a window opened beside the first lists the same work.
            let first = c.window();
            let second = c.window();
            for view in [&first, &second] {
                let rows: Vec<String> = of_kind(view.tree(), "ui.ListRow")
                    .iter()
                    .map(|row| text_prop(row, "title"))
                    .collect();
                assert_eq!(rows, ["6*7"], "{:?}", dump(view.tree()));
            }
        }

        phase conversion_turns_one_unit_into_another;
        {
            let c = Calc::new();
            // A person chooses Convert from the window's modes.
            c.choose_mode(1);
            let view = c.window();
            // Each quantity starts at a pair of its own: a metre to feet, and then mass's own.
            assert!(
                texts(view.tree()).iter().any(|t| t.as_str() == "1 m = 3.28084 ft"),
                "the conversion reads:\n{}",
                dump(view.tree())
            );
            assert_eq!(of_kind(view.tree(), "ui.Dropdown").len(), 2, "from and to");
            // An amount keeps six significant digits, as a person typing one reads it.
            let mut view = c.window();
            let amount = of_kind(view.tree(), "ui.TextInput")
                .into_iter()
                .find(|field| {
                    field.props.get("placeholder") == Some(&Value::text("Amount"))
                })
                .unwrap_or_else(|| panic!("the amount field:\n{}", dump(view.tree())))
                .key
                .clone();
            view.edit(&amount, &Value::text("40")).unwrap();
            view.poll_patches().unwrap();
            assert!(
                texts(view.tree()).iter().any(|t| t.as_str() == "40 m = 131.234 ft"),
                "an amount reads six significant digits:\n{}",
                dump(view.tree())
            );
            view.edit(&amount, &Value::text("1")).unwrap();
            view.poll_patches().unwrap();
            // Swapping exchanges the pair, and the amount reads in the other unit.
            let swap = of_kind(view.tree(), "ui.Button")
                .into_iter()
                .find(|button| button.props.get("label") == Some(&Value::text("Swap")))
                .unwrap_or_else(|| panic!("the swap button:\n{}", dump(view.tree())))
                .key
                .clone();
            view.fire(&swap, "press").unwrap();
            view.poll_patches().unwrap();
            assert!(
                texts(view.tree()).iter().any(|t| t.as_str() == "1 ft = 0.3048 m"),
                "swapping reads the pair the other way:\n{}",
                dump(view.tree())
            );
            let swap = of_kind(view.tree(), "ui.Button")
                .into_iter()
                .find(|button| button.props.get("label") == Some(&Value::text("Swap")))
                .unwrap()
                .key
                .clone();
            view.fire(&swap, "press").unwrap();
            view.poll_patches().unwrap();
            // And chooses the quantity from the window's own segments.
            c.press_segment("Mass");
            let mass = c.window();
            assert!(
                texts(mass.tree()).iter().any(|t| t.as_str() == "1 kg = 2.20462 lb"),
                "mass converts kilograms to pounds:\n{}",
                dump(mass.tree())
            );
            c.press_segment("Temperature");
            let warm = c.window();
            assert!(
                texts(warm.tree()).iter().any(|t| t.as_str() == "1 °C = 33.8 °F"),
                "temperature's units do not share a zero:\n{}",
                dump(warm.tree())
            );
            // Money is refused in words, not converted from a rate nobody asked.
            c.press_segment("Currency");
            let money = c.window();
            assert!(
                texts(money.tree())
                    .iter()
                    .any(|t| t.starts_with("A rate has to come from somewhere")),
                "money says why it is not converted:\n{}",
                dump(money.tree())
            );
        }

        phase curves_are_added_and_deleted_and_the_graph_is_drawn;
        {
            let c = Calc::new();
            let curve = c.add_curve("sin(x)");
            assert_eq!(c.rt.read(&curve, "expr").unwrap(), Value::text("sin(x)"));
            assert_eq!(c.rt.read(&curve, "visible").unwrap(), Value::Bool(true));
            c.choose_mode(2);
            let view = c.window();
            let drawings = drawn(view.tree());
            assert_eq!(drawings.len(), 1, "one plot");
            // The grid's lines and labels, the curve, and the samples the pointer reads.
            assert!(shape_count(drawings[0]) > 14 + 64, "{}", shape_count(drawings[0]));
            c.call("delete_curve", vec![Value::resource(&curve)]);
            let after = c.window();
            assert!(
                of_kind(after.tree(), "ui.Checkbox").is_empty(),
                "no curve is left to show:\n{}",
                dump(after.tree())
            );
        }

        phase surfaces_are_added_and_deleted_and_the_graph_opens_with_a_starter;
        {
            let c = Calc::new();
            c.choose_mode(3);
            let starter = c.window();
            assert_eq!(drawn(starter.tree()).len(), 1, "the starter surface is drawn");
            let surface = c.add_surface("sin(x)*cos(y)");
            assert_eq!(c.rt.read(&surface, "expr").unwrap(), Value::text("sin(x)*cos(y)"));
            let own = c.window();
            let graph = drawn(own.tree())[0];
            assert_eq!(
                mesh_cells(graph),
                12 * 12,
                "the surface is drawn as cells, not as bands"
            );
            assert!(
                shape_count(graph) > 7,
                "and the floor grid stands under them"
            );
            c.call("delete_surface", vec![Value::resource(&surface)]);
            let back = c.window();
            assert_eq!(drawn(back.tree()).len(), 1, "the starter stands again");
        }

        phase a_calculation_is_removed_and_the_record_cleared;
        {
            let c = Calc::new();
            let first = c.work_out_ref("1+1");
            c.worked_out("2+2");
            c.call("forget", vec![Value::resource(&first)]);
            let one = c.window();
            assert_eq!(of_kind(one.tree(), "ui.ListRow").len(), 1, "one is left");
            c.call("clear", vec![Value::resource(&c.root)]);
            let none = c.window();
            assert!(of_kind(none.tree(), "ui.ListRow").is_empty(), "the record is cleared");
        }

        phase a_text_that_is_no_calculation_says_what_is_wrong;
        {
            let c = Calc::new();
            let mut view = c.window();
            let field = of_kind(view.tree(), "ui.TextInput")[0].key.clone();
            for (typed, why) in [
                ("(1,8)", "Use a decimal point. Commas separate arguments."),
                ("1,8", "Use a decimal point. Commas separate arguments."),
                ("(2+3", "Close the bracket"),
                ("2 +", "Enter the next value"),
                ("nope(2)", "Unknown function"),
                ("$2", "Unsupported character"),
                ("2)", "Check the end of the expression"),
            ] {
                view.edit(&field, &Value::text(typed)).unwrap();
                view.poll_patches().unwrap();
                let result = of_kind(view.tree(), "ui.TextInput")
                    .into_iter()
                    .find(|input| {
                        input.props.get("placeholder").and_then(Value::as_text) == Some("Result")
                    })
                    .expect("the result field");
                assert_eq!(
                    result.props.get("text").and_then(Value::as_text),
                    Some(why),
                    "`{typed}` says why it is no calculation:\n{}",
                    dump(view.tree())
                );
            }
        }

        phase the_graph_pans_up_and_zooms_each_axis_on_its_own;
        {
            let c = Calc::new();
            c.choose_mode(2);
            let mut view = c.window();
            let drawing = of_kind(view.tree(), "ui.Drawing")[0].key.clone();
            // Left to right along x, then top to bottom along y.
            assert_eq!(
                shape_texts(of_kind(view.tree(), "ui.Drawing")[0]),
                ["-10", "10", "10", "-10"],
                "both axes start at ten"
            );
            // Taller takes the y range alone: the x numbers stay where they were.
            let taller = of_kind(view.tree(), "ui.Button")
                .into_iter()
                .find(|button| button.props.get("label").and_then(Value::as_text) == Some("Taller"))
                .expect("the Taller button")
                .key
                .clone();
            view.press(&taller).unwrap();
            view.poll_patches().unwrap();
            let taller_numbers = shape_texts(of_kind(view.tree(), "ui.Drawing")[0]);
            assert_eq!(
                taller_numbers,
                ["-10", "10", "15", "-15"],
                "the y range grew and the x range did not"
            );
            // A drag down the drawing pans the graph up: the height it moved stays under the hand.
            let drag = |view: &tilolang_runtime::ViewInstance, event: &str, at: f64| {
                view.fire_with(
                    &drawing,
                    event,
                    Some(&Value::List(vec![Value::Float(0.5), Value::Float(at)])),
                )
                .unwrap();
            };
            drag(&view, "drag_start", 0.5);
            drag(&view, "drag", 0.25);
            view.poll_patches().unwrap();
            assert_eq!(
                shape_texts(of_kind(view.tree(), "ui.Drawing")[0]),
                ["-10", "10", "7.5", "-22.5"],
                "the y range followed the hand up, and x did not move"
            );
        }
        phase every_calculation_action_says_what_it_did;
        {
            let c = Calc::new();
            let did = |name: &str| {
                c.app
                    .meta()
                    .actions
                    .iter()
                    .find(|action| action.name == name)
                    .and_then(|action| action.did.clone())
            };
            for (action, words) in [
                ("calculate", "calculated"),
                ("copy_text", "copied from the calculator"),
                ("add_curve", "added a curve"),
                ("add_surface", "added a surface"),
                ("delete_curve", "deleted a curve"),
                ("delete_surface", "deleted a surface"),
                ("forget", "removed a calculation"),
                ("clear", "cleared the calculations"),
            ] {
                assert_eq!(did(action).as_deref(), Some(words), "{action} in history");
            }
        }
    }
}

#[cfg(test)]
mod calculator_history {
    //! The calculator's record, as its window reads it on the device's store: every calculation a
    //! person works out appends to the pane of the ones before it, newest first, while the window is
    //! open.

    use tilolang_runtime::{UiNode, Value, ViewInstance};

    use crate::fixtures::{Replica, Workspace};

    const SOURCE: &str = include_str!("../../../../apps/tl/calculator/app.tl");
    const IDS: &str = include_str!("../../../../apps/tl/calculator/app.ids");
    const APP: &str = "so.tilo.calculator";

    fn history(view: &ViewInstance) -> String {
        view.tree()
            .first_of_kind("ui.VirtualList")
            .expect("the window holds the history list")
            .key
            .clone()
    }

    fn text(node: &UiNode, prop: &str) -> String {
        node.props
            .get(prop)
            .and_then(Value::as_text)
            .unwrap_or_default()
            .to_owned()
    }

    fn find<'a>(node: &'a UiNode, kind: &str) -> Option<&'a UiNode> {
        if node.kind == kind {
            return Some(node);
        }
        node.children.iter().find_map(|child| find(child, kind))
    }

    /// The rows the pane draws, in order: each row's own `ui.ListRow`, inside the fragment that
    /// stands for it.
    fn rows(view: &mut ViewInstance, list: &str) -> Vec<(String, String)> {
        let len = view.list_len(list).expect("the history list has a length");
        let mut built = Vec::new();
        for index in 0..len {
            if let Some(row) = view.row(list, index).unwrap().cloned() {
                match find(&row, "ui.ListRow") {
                    Some(list_row) => {
                        built.push((text(list_row, "title"), text(list_row, "value")));
                    }
                    None => built.push((format!("<no row: {}>", row.kind), String::new())),
                }
            }
        }
        built
    }

    #[test]
    fn each_calculation_appends_to_the_windows_history() {
        let (ada, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, IDS)]);
        ada.commit();
        // The window is open before the first calculation, as a person's is.
        let mut view = ada.view(APP);
        view.poll_patches().unwrap();
        let root = Value::resource(&ada.root(APP));
        for (index, (expr, result)) in [("7*8", "56"), ("sin(pi/6)", "0.5"), ("5!", "120")]
            .into_iter()
            .enumerate()
        {
            ada.call(APP, "calculate", vec![root.clone(), Value::text(expr)]);
            view.poll_patches().unwrap();
            // The record holds every calculation so far: the window was open before the first.
            match ada.read(&ada.root(APP), "calculations") {
                Value::List(items) => assert_eq!(items.len(), index + 1, "after {expr} ({result})"),
                other => panic!("the record reads {other:?} after {expr}"),
            }
            if view.tree().first_of_kind("ui.VirtualList").is_some() {
                let list = history(&view);
                assert_eq!(
                    rows(&mut view, &list).len(),
                    index + 1,
                    "the pane lists every calculation after {expr}"
                );
            } else {
                panic!("the window draws no history list after {expr}");
            }
        }
        let list = history(&view);
        assert_eq!(
            rows(&mut view, &list),
            vec![
                ("5!".to_owned(), "120".to_owned()),
                ("sin(pi/6)".to_owned(), "0.5".to_owned()),
                ("7*8".to_owned(), "56".to_owned()),
            ],
            "every calculation stands in the pane, newest first"
        );
    }

    /// The same walk a person makes at a real window: the calculator opened, then the keys pressed,
    /// while the pane of earlier calculations grows beside the display.
    #[cfg(target_os = "linux")]
    mod window {
        use std::rc::Rc;

        use tilo_app_window::AppWindow;
        use tilo_render_protocol::patch::local::pair;
        use tilolang_tilo::background::Waker;
        use tilolang_tilo::host::{Host, RootView};
        use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
        use tilolang_tilo::names::Installed;
        use ui::headless::Driver;

        const SOURCE: &str = include_str!("../../../../apps/tl/calculator/app.tl");
        const IDS: &str = include_str!("../../../../apps/tl/calculator/app.ids");
        const APP: &str = "so.tilo.calculator";
        const SIZE: (u32, u32) = (1280, 800);
        /// How many times the window and its instance may answer each other before the frames are
        /// taken as they are.
        const EXCHANGES: usize = 24;

        fn opened(size: (u32, u32)) -> (Instance, Driver) {
            let (app_end, window_end) = pair();
            let mut instance = Instance::new(
                Config {
                    app: APP.to_owned(),
                    me: "ada".into(),
                    mode: Mode::Live,
                    device: None,
                    store: tilolang_tilo::resources::ResourceStore::in_memory(),
                    root: RootView::default(),
                    sink: None,
                    link_home: None,
                },
                Rc::new(
                    crate::common::StaticPlatform::with_loader(|host| {
                        host.load_builtin(SOURCE, IDS)
                            .expect("the Calculator package");
                        0
                    })
                    .with_now("2026-11-29T09:00:00Z"),
                ),
                Rc::new(Installed),
                Box::new(app_end),
            );
            instance.sync();
            let window = AppWindow::new(Box::new(window_end), Vec::new());
            let mut theme = tilo_ui_base::Theme::light();
            theme.reduce_motion = true;
            let mut harness =
                Driver::new_with_theme(ui::State::new(), Box::new(window), size, theme);
            harness.send(&ui::winit::event::WindowEvent::Focused(true));
            harness.present_in_window_bar();
            harness.host_window_controls();
            let mut off = (instance, harness);
            exchange(&mut off.0, &mut off.1);
            off
        }

        fn exchange(instance: &mut Instance, harness: &mut Driver) {
            crate::common::exchange_driver(instance, harness, EXCHANGES);
        }

        /// Whether the window draws `name` with room on the window: a control its tree names but
        /// lays out nowhere is not one a person presses or reads.
        fn drawn(harness: &Driver, name: &str) -> bool {
            let Some(id) = harness.a11y_node_named(name) else {
                return false;
            };
            harness
                .a11y_nodes()
                .into_iter()
                .find(|(node, _)| *node == id)
                .and_then(|(_, node)| node.bounds())
                .is_some_and(|b| b.x1 > b.x0 && b.y1 > b.y0)
        }

        fn key_center(harness: &Driver, name: &str) -> (f64, f64) {
            let Some(id) = harness.a11y_node_named(name) else {
                let said: Vec<String> = harness
                    .a11y_nodes()
                    .into_iter()
                    .filter_map(|(_, node)| node.label().map(str::to_owned))
                    .collect();
                panic!("the window draws {name}: it reads {said:?}");
            };
            harness
                .a11y_nodes()
                .into_iter()
                .find(|(node, _)| *node == id)
                .and_then(|(_, node)| node.bounds())
                .map(|b| (b.x0.midpoint(b.x1), b.y0.midpoint(b.y1)))
                .expect("the control stands somewhere")
        }

        fn press(instance: &mut Instance, harness: &mut Driver, name: &str) {
            let at = key_center(harness, name);
            harness.click_at(at.0, at.1);
            exchange(instance, harness);
        }

        fn work_out(instance: &mut Instance, harness: &mut Driver, keys: &[&str]) {
            for key in keys {
                press(instance, harness, key);
            }
            exchange(instance, harness);
        }

        #[test]
        fn unfinished_sums_keep_the_phone_keys_under_the_finger() {
            for size in [(320, 568), (390, 844)] {
                let (mut instance, mut harness) = opened(size);
                let seven = key_center(&harness, "7");
                let plus = key_center(&harness, "+");
                for at in [seven, plus, seven] {
                    harness.click_at(at.0, at.1);
                    exchange(&mut instance, &mut harness);
                    assert_eq!(key_center(&harness, "7"), seven);
                    assert_eq!(key_center(&harness, "+"), plus);
                }
                press(&mut instance, &mut harness, "=");
                assert!(drawn(&harness, "7+7"));
            }
        }

        #[test]
        fn the_keys_fill_the_pane_of_earlier_calculations() {
            let (mut instance, mut harness) = opened(SIZE);
            work_out(&mut instance, &mut harness, &["AC", "7", "×", "8", "="]);
            assert!(
                drawn(&harness, "Earlier"),
                "the pane of earlier calculations stands on the window"
            );
            assert!(
                drawn(&harness, "7*8"),
                "the worked out calculation stands in the Earlier pane"
            );
            work_out(&mut instance, &mut harness, &["AC", "5", "!", "="]);
            assert!(drawn(&harness, "7*8"), "the first calculation stays");
            assert!(drawn(&harness, "5!"), "the newest joins it");
        }
    }
}
