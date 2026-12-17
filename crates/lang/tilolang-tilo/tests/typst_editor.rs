//! The Typst editor (`apps/tl/typst-editor/app.tl`) end to end: a document typeset, its pages
//! drawn and its words read through the device's engine; what a failed typeset keeps; the
//! outline and the places the window goes to; and its window, with the source and the page.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::common::*;
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value, ViewInstance};

    const SOURCE: &str = include_str!("../../../../apps/tl/typst-editor/app.tl");
    #[cfg(target_os = "linux")]
    const IDS: &str = include_str!("../../../../apps/tl/typst-editor/app.ids");

    /// The PDF the engine typesets every document into.
    const TYPESET: &[u8] = b"%PDF-1.7 a document";

    /// Where the device keeps [`TYPESET`].
    fn pdf_url() -> String {
        format!("tilo-blob://{}", blake3::hash(TYPESET).to_hex())
    }

    /// What the device's engine answers a typeset with.
    #[derive(Clone)]
    struct Answer {
        ok: bool,
        pages: Vec<(String, f64, f64)>,
        problems: Vec<(String, String, i64, i64)>,
        pdf: Option<String>,
        trouble: String,
    }

    impl Default for Answer {
        fn default() -> Self {
            Self {
                ok: true,
                pages: vec![
                    ("look-a".to_owned(), 595.0, 842.0),
                    ("look-b".to_owned(), 595.0, 842.0),
                ],
                problems: Vec::new(),
                pdf: Some(pdf_url()),
                trouble: String::new(),
            }
        }
    }

    /// The device's engine: what it was asked, and the answer it gives.
    #[derive(Clone, Default)]
    struct Engine {
        asked: Rc<RefCell<Vec<(String, String)>>>,
        answer: Rc<RefCell<Answer>>,
    }

    impl Engine {
        fn ops(&self) -> Vec<String> {
            self.asked
                .borrow()
                .iter()
                .map(|(op, _)| op.clone())
                .collect()
        }

        fn inputs_of(&self, op: &str) -> Vec<String> {
            self.asked
                .borrow()
                .iter()
                .filter(|(asked, _)| asked == op)
                .map(|(_, input)| input.clone())
                .collect()
        }

        fn compile_answer(&self) -> String {
            let answer = self.answer.borrow().clone();
            let (url, name, size) = answer.pdf.as_ref().map_or_else(
                || ("null".to_owned(), "null".to_owned(), "null".to_owned()),
                |url| {
                    (
                        format!("\"{url}\""),
                        "\"document.pdf\"".to_owned(),
                        "10".to_owned(),
                    )
                },
            );
            let trouble = if answer.trouble.is_empty() {
                "null".to_owned()
            } else {
                let said = &answer.trouble;
                format!("\"{said}\"")
            };
            format!(
                r#"{{"ok":{},"elapsed_ms":12,"pdf_url":{url},"pdf_name":{name},"pdf_size":{size},"pdf_trouble":{trouble}}}"#,
                answer.ok
            )
        }

        fn pages_answer(&self) -> String {
            let answer = self.answer.borrow().clone();
            let pages: Vec<String> = answer
                .pages
                .iter()
                .map(|(look, width, height)| {
                    format!(r#"{{"width":{width},"height":{height},"look":"{look}"}}"#)
                })
                .collect();
            format!("[{}]", pages.join(","))
        }

        fn problems_answer(&self) -> String {
            let answer = self.answer.borrow().clone();
            let problems: Vec<String> = answer
                .problems
                .iter()
                .map(|(kind, message, line, column)| {
                    format!(
                        r#"{{"kind":"{kind}","message":"{message}","line":{line},"column":{column},"end_line":{line},"end_column":{column},"hints":[]}}"#
                    )
                })
                .collect();
            format!("[{}]", problems.join(","))
        }
    }

    impl tilolang_engine::Provider for Engine {
        fn call(&self, op: &str, input: &str) -> Result<String, String> {
            self.asked
                .borrow_mut()
                .push((op.to_owned(), input.to_owned()));
            match op {
                "compile" => Ok(self.compile_answer()),
                "pages" => Ok(self.pages_answer()),
                "problems" => Ok(self.problems_answer()),
                "outline" => Ok(
                    r#"[{"line":1,"level":1,"title":"Hello"},{"line":4,"level":2,"title":"More"}]"#
                        .to_owned(),
                ),
                "picture" => {
                    let page = page_of(input);
                    let width = width_of(input);
                    Ok(format!(
                        r#"{{"url":"tilo-blob://page-{page}-{width}","name":"page-{page}.png","media":"image/png","size":3}}"#
                    ))
                }
                "text" => Ok(
                    r#"[{"text":"H","x0":10.0,"x1":20.0,"top":10.0,"bottom":20.0,"line":0},{"text":"i","x0":20.0,"x1":30.0,"top":10.0,"bottom":20.0,"line":0},{"text":"lower","x0":10.0,"x1":30.0,"top":40.0,"bottom":50.0,"line":1}]"#
                        .to_owned(),
                ),
                other => Err(format!("`{other}` is no op this device runs")),
            }
        }
    }

    fn page_of(input: &str) -> i64 {
        serde_json::from_str::<serde_json::Value>(input)
            .ok()
            .and_then(|ask| ask.get("page").and_then(serde_json::Value::as_i64))
            .unwrap_or(0)
    }

    fn width_of(input: &str) -> i64 {
        serde_json::from_str::<serde_json::Value>(input)
            .ok()
            .and_then(|ask| ask.get("width").and_then(serde_json::Value::as_i64))
            .unwrap_or(0)
    }

    struct Desk {
        rt: Runtime,
        app: App,
        lib: ResourceRef,
        engine: Engine,
        device: Files,
    }

    impl Desk {
        fn new() -> Self {
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            let engine = Engine::default();
            rt.set_engine(DeviceEngine::new(engine.clone(), &Files::default()));
            let device = Files::default();
            device.keeping("document.pdf", "application/pdf", TYPESET);
            rt.set_blobs(device.clone());
            let board = Clipboard::default();
            rt.set_clipboard(board);
            let app = App::compile(SOURCE, &[]);
            app.load(&rt);
            let lib = rt.create_root("Library").unwrap();
            Self {
                rt,
                app,
                lib,
                engine,
                device,
            }
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            let out = self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap();
            assert!(
                matches!(out, InvokeOutcome::Done(_)),
                "{action} is done: {out:?}"
            );
            out
        }

        fn new_document(&self) -> ResourceRef {
            returned_ref(self.call("new_document", vec![Value::resource(&self.lib)]))
        }

        fn window(&self, d: &ResourceRef) -> ViewInstance {
            let mut window = self
                .rt
                .open_view(&me(), &self.app.view("editor"), vec![Value::resource(d)])
                .unwrap();
            window.set_lazy_rows(false).unwrap();
            window
        }

        fn words(&self, d: &ResourceRef, action: &str, mut args: Vec<Value>) -> String {
            args.insert(0, Value::resource(d));
            match self.call(action, args) {
                InvokeOutcome::Done(Value::Text(text)) => text,
                other => panic!("{action} answers text: {other:?}"),
            }
        }

        fn page(&self, d: &ResourceRef, at: usize) -> ResourceRef {
            self.records(d, "pages")
                .into_iter()
                .nth(at)
                .expect("the document has that page")
        }

        /// A `.typ` a person chose, as the device hands it over.
        fn typ_file(&self, name: &str, words: &str) -> Value {
            Value::file(self.device.keeping(name, "text/plain", words.as_bytes()))
        }
    }

    impl Reads for Desk {
        fn rt(&self) -> &Runtime {
            &self.rt
        }
    }

    tilo_test_env::scenario! {
        fn e2e_typst_editor_1;

        phase a_document_typesets_into_its_pages_a_pdf_and_its_outline;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            assert_eq!(desk.text(&d, "name"), "Untitled.typ");
            assert!(
                desk.flag(&d, "typesets"),
                "the answer says it typesets, and the trouble is {:?}",
                desk.text(&d, "trouble")
            );
            assert_eq!(desk.number(&d, "took_ms"), 12);
            assert_eq!(desk.text(&d, "trouble"), "");
            assert_eq!(
                desk.engine.ops().first().map(String::as_str),
                Some("compile"),
                "a new document is typeset"
            );
            assert!(
                desk.engine.ops().contains(&"outline".to_owned()),
                "its headings are read"
            );
            let pages = desk.records(&d, "pages");
            assert_eq!(pages.len(), 2, "both pages are laid out");
            assert_eq!(desk.text(&pages[0], "look"), "look-a");
            assert_eq!(desk.text(&d, "pdf"), pdf_url());
            let headings = desk.records(&d, "headings");
            assert_eq!(headings.len(), 2, "both headings are read");
            assert_eq!(desk.text(&headings[0], "title"), "Hello");
            assert_eq!(desk.number(&headings[1], "level"), 2);
        }

        phase a_typeset_that_fails_keeps_the_page_and_says_why;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            desk.engine.answer.borrow_mut().ok = false;
            desk.engine.answer.borrow_mut().pages = Vec::new();
            desk.engine.answer.borrow_mut().pdf = None;
            desk.engine.answer.borrow_mut().problems = vec![(
                "error".to_owned(),
                "unknown variable: missing".to_owned(),
                3,
                7,
            )];
            desk.text(&d, "typeset"); // read once, so the helper is used on a field that exists
            desk.call("typeset", vec![Value::resource(&d)]);
            assert!(!desk.flag(&d, "typesets"));
            assert!(desk.flag(&d, "stale"), "the last good page is kept, marked");
            assert_eq!(
                desk.text(&d, "trouble"),
                "unknown variable: missing",
                "the blocking problem is what a person reads"
            );
            assert_eq!(desk.records(&d, "pages").len(), 2, "the pages stay");
            assert_eq!(desk.text(&d, "pdf"), "", "a stale PDF is not exported");
            let problems = desk.records(&d, "problems");
            assert_eq!(problems.len(), 1);
            assert_eq!(desk.number(&problems[0], "line"), 3);
        }

        phase zoom_in_out_and_fit_change_the_width_the_pages_are_drawn_at;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            let mut window = desk.window(&d);
            window.set_space("", tilolang_runtime::Space::from_rem(120.0, 50.0));
            window.poll_patches().expect("the window draws");
            settle_clock(&mut window);
            let drawn = |desk: &Desk| {
                drawn_widths(&desk.engine)
                    .last()
                    .copied()
                    .expect("the window drew a page")
            };
            let fitted = drawn(&desk);
            // The page shows the picture drawn at the fit width, and every page is drawn there.
            let shown = |window: &ViewInstance| {
                of_kind(window.tree(), "ui.Image")
                    .into_iter()
                    .filter_map(|image| image.props.get("src").and_then(Value::as_text))
                    .map(str::to_owned)
                    .collect::<Vec<String>>()
            };
            assert_eq!(
                shown(&window),
                vec![
                    format!("tilo-blob://page-1-{fitted}"),
                    format!("tilo-blob://page-2-{fitted}"),
                ],
                "the pages show the pictures drawn at the column's width"
            );
            // Zoom in draws them exactly one step wider, zoom out exactly one step narrower, and
            // fit draws them at the column again.
            press_clock(&mut window, "Zoom in");
            assert_eq!(drawn(&desk), fitted + 120, "zoom in goes one step wider");
            press_clock(&mut window, "Zoom out");
            assert_eq!(drawn(&desk), fitted, "zoom out comes back a step");
            press_clock(&mut window, "Zoom in");
            press_clock(&mut window, "Zoom in");
            assert_eq!(drawn(&desk), fitted + 240, "each step is 120 pixels");
            press_clock(&mut window, "Fit width");
            assert_eq!(
                drawn(&desk),
                fitted,
                "fit draws them at the column again"
            );
            assert_eq!(
                shown(&window),
                vec![
                    format!("tilo-blob://page-1-{fitted}"),
                    format!("tilo-blob://page-2-{fitted}"),
                ],
                "fit draws the pictures at the column's width again"
            );
            // The document's thumbnails are its own: a trigger draws them, and the window's page
            // keeps the picture it drew.
            desk.call("draw_thumb", vec![Value::resource(&d)]);
            let page = desk.page(&d, 0);
            assert_eq!(
                desk.text(&page, "thumb"),
                "tilo-blob://page-1-132",
                "the document's thumbnails are drawn apart from the window's pictures"
            );
            assert_eq!(
                shown(&window)[0],
                format!("tilo-blob://page-1-{fitted}"),
                "and the window's page keeps the picture it drew"
            );
            for _ in 0..20 {
                press_clock(&mut window, "Zoom out");
            }
            assert_eq!(
                drawn(&desk),
                240,
                "the zoom stops at a page's smallest readable width"
            );
        }

        phase a_page_is_drawn_from_the_typeset_it_shows;
        {
            let desk = Desk::new();
            let file = desk.typ_file("letter.typ", "= A letter\n\nBody.\n");
            let d = returned_ref(desk.call("open_typ", vec![Value::resource(&desk.lib), file]));
            // The document stops typesetting: a window opened on it shows the last page that did.
            desk.engine.answer.borrow_mut().ok = false;
            desk.call("typeset", vec![Value::resource(&d)]);
            assert!(desk.flag(&d, "stale"));
            let mut window = desk.window(&d);
            window.set_space("", tilolang_runtime::Space::from_rem(120.0, 50.0));
            settle_clock(&mut window);
            let asked = desk.engine.inputs_of("picture");
            assert!(!asked.is_empty(), "the window drew its page");
            assert!(
                asked.iter().all(|ask| ask.contains("Body.")),
                "the picture comes from the typeset the page shows: {asked:?}"
            );
            assert!(
                asked.iter().all(|ask| !ask.contains("undefined_thing")),
                "not from the source that stopped typesetting"
            );
        }

        phase the_page_a_window_opens_on_is_drawn_first_and_once;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            desk.engine.answer.borrow_mut().pages = (1..=8)
                .map(|at| (format!("look-{at}"), 595.0, 842.0))
                .collect();
            desk.call("typeset", vec![Value::resource(&d)]);
            let sixth = desk.page(&d, 5);
            desk.call(
                "turn_to",
                vec![Value::resource(&d), Value::resource(&sixth)],
            );
            let mut window = desk.window(&d);
            window.set_space("", tilolang_runtime::Space::from_rem(120.0, 50.0));
            settle_clock(&mut window);
            let asked: Vec<i64> = desk
                .engine
                .inputs_of("picture")
                .iter()
                .map(|input| page_of(input))
                .collect();
            assert_eq!(asked.len(), 8, "every page is drawn once: {asked:?}");
            assert_eq!(
                asked.first(),
                Some(&6),
                "the page the reader was on is drawn first: {asked:?}"
            );
            let mut once = asked.clone();
            once.sort_unstable();
            assert_eq!(once, (1..=8).collect::<Vec<i64>>(), "each page once: {asked:?}");
        }

        phase the_page_that_is_typed_into_keeps_its_picture_until_the_new_one_arrives;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            let mut window = desk.window(&d);
            window.set_space("", tilolang_runtime::Space::from_rem(120.0, 50.0));
            window.poll_patches().expect("the window draws");
            settle_clock(&mut window);
            let pictures = |window: &ViewInstance| {
                of_kind(window.tree(), "ui.Image")
                    .into_iter()
                    .filter_map(|image| image.props.get("src").and_then(Value::as_text))
                    .map(str::to_owned)
                    .collect::<Vec<String>>()
            };
            let before = pictures(&window);
            assert_eq!(before.len(), 2, "both pages show their picture: {before:?}");
            // The first page's text changes.
            desk.engine.answer.borrow_mut().pages[0].0 = "look-a-edited".to_owned();
            desk.call("typeset", vec![Value::resource(&d)]);
            for frame in 0..40 {
                window.poll_patches().expect("the window draws");
                let shown = pictures(&window);
                assert_eq!(
                    shown.len(),
                    2,
                    "the page being typed into keeps its picture on frame {frame}: {shown:?}"
                );
                assert_eq!(
                    shown[0], before[0],
                    "it shows the address it drew until the new one arrives: {shown:?}"
                );
                if of_kind(window.tree(), "ui.Timer").is_empty() {
                    return;
                }
                let timer = of_kind(window.tree(), "ui.Timer")[0].key.clone();
                window.fire(&timer, "tick").expect("the clock strikes");
            }
            panic!("the window draws its pages: {:?}", pictures(&window));
        }

        phase an_unchanged_page_keeps_its_picture_and_a_changed_one_is_drawn_again;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            let mut window = desk.window(&d);
            window.set_space("", tilolang_runtime::Space::from_rem(120.0, 50.0));
            settle_clock(&mut window);
            let before = desk.engine.inputs_of("picture").len();
            assert_eq!(before, 2, "both pages have their picture");
            // A new typeset changes only the second page.
            desk.engine.answer.borrow_mut().pages = vec![
                ("look-a".to_owned(), 595.0, 842.0),
                ("look-c".to_owned(), 595.0, 900.0),
            ];
            desk.call("typeset", vec![Value::resource(&d)]);
            window.poll_patches().expect("the window draws");
            settle_clock(&mut window);
            assert_eq!(
                desk.engine.inputs_of("picture").len() - before,
                1,
                "only the page that draws something else is drawn again"
            );
        }

        phase a_page_that_draws_the_same_keeps_its_thumbnail_and_one_that_draws_else_is_drawn_again;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            desk.call("draw_thumb", vec![Value::resource(&d)]);
            desk.call("draw_thumb", vec![Value::resource(&d)]);
            let first = desk.page(&d, 0);
            let second = desk.page(&d, 1);
            assert_eq!(desk.text(&first, "thumb"), "tilo-blob://page-1-132");
            assert_eq!(desk.text(&second, "thumb"), "tilo-blob://page-2-132");
            // A new typeset leaves the first page as it was and changes the second.
            desk.engine.answer.borrow_mut().pages = vec![
                ("look-a".to_owned(), 595.0, 842.0),
                ("look-c".to_owned(), 595.0, 900.0),
            ];
            desk.call("typeset", vec![Value::resource(&d)]);
            let kept = desk.page(&d, 0);
            let changed = desk.page(&d, 1);
            assert_eq!(
                desk.text(&kept, "thumb"),
                "tilo-blob://page-1-132",
                "a page that draws the same keeps its thumbnail"
            );
            assert_eq!(
                desk.text(&changed, "thumb"),
                "",
                "a page that draws something else is drawn again"
            );
            assert!((desk.float(&changed, "height") - 900.0).abs() < f64::EPSILON);
        }

        phase the_window_draws_the_next_thumbnail;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            desk.call("draw_thumb", vec![Value::resource(&d)]);
            let first = desk.page(&d, 0);
            assert_eq!(desk.text(&first, "thumb"), "tilo-blob://page-1-132");
            let second = desk.page(&d, 1);
            assert_eq!(desk.text(&second, "thumb"), "", "one thumbnail a call");
            desk.call("draw_thumb", vec![Value::resource(&d)]);
            assert_eq!(desk.text(&second, "thumb"), "tilo-blob://page-2-132");
            let asked = desk.engine.inputs_of("picture").len();
            desk.call("draw_thumb", vec![Value::resource(&d)]);
            assert_eq!(
                desk.engine.inputs_of("picture").len(),
                asked,
                "every page has its thumbnail: nothing is drawn again"
            );
        }

        phase a_problem_goes_to_its_line_and_the_window_comes_back_to_the_page;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            desk.engine.answer.borrow_mut().ok = false;
            desk.engine.answer.borrow_mut().problems =
                vec![("warning".to_owned(), "unused variable".to_owned(), 7, 3)];
            desk.call("typeset", vec![Value::resource(&d)]);
            let problem = desk
                .records(&d, "problems")
                .into_iter()
                .next()
                .expect("a problem");
            desk.call("problems", vec![Value::resource(&d)]);
            assert_eq!(desk.text(&d, "showing"), "problems");
            desk.call(
                "go_to_problem",
                vec![Value::resource(&d), Value::resource(&problem)],
            );
            assert_eq!(
                desk.text(&d, "showing"),
                "split",
                "the editor shows the place"
            );
            assert!(
                desk.text(&d, "reveal").starts_with("7:3:"),
                "the editor is asked for the problem's line and column: {}",
                desk.text(&d, "reveal")
            );
            assert_eq!(desk.number(&d, "reveals"), 1);
        }

        phase a_heading_goes_to_its_line_every_time_it_is_asked;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            let heading = desk
                .records(&d, "headings")
                .into_iter()
                .next()
                .expect("a heading");
            desk.call(
                "go_to_heading",
                vec![Value::resource(&d), Value::resource(&heading)],
            );
            let first = desk.text(&d, "reveal");
            desk.call(
                "go_to_heading",
                vec![Value::resource(&d), Value::resource(&heading)],
            );
            assert_ne!(
                desk.text(&d, "reveal"),
                first,
                "the same heading asked for again shows again"
            );
            assert!(desk.text(&d, "reveal").starts_with("1:1:"));
        }
    }

    tilo_test_env::scenario! {
        fn e2e_typst_editor_2;

        phase the_views_switch_between_the_source_the_page_the_problems_and_the_outline;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            assert_eq!(
                desk.text(&d, "showing"),
                "split",
                "a document opens beside its page"
            );
            desk.call("editor_view", vec![Value::resource(&d)]);
            assert_eq!(desk.text(&d, "showing"), "editor");
            desk.call("preview_view", vec![Value::resource(&d)]);
            assert_eq!(desk.text(&d, "showing"), "preview");
            desk.call("outline", vec![Value::resource(&d)]);
            assert_eq!(desk.text(&d, "showing"), "outline");
            desk.call("outline", vec![Value::resource(&d)]);
            assert_eq!(
                desk.text(&d, "showing"),
                "split",
                "the same button puts it away"
            );
            desk.call("problems", vec![Value::resource(&d)]);
            assert_eq!(desk.text(&d, "showing"), "problems");
            desk.call("side_by_side", vec![Value::resource(&d)]);
            assert_eq!(desk.text(&d, "showing"), "split");
        }

        phase a_typ_file_opens_as_the_document_it_is;
        {
            let desk = Desk::new();
            let file = desk.typ_file("report.typ", "= Report\n\nBody.\n");
            let d = returned_ref(desk.call("open_typ", vec![Value::resource(&desk.lib), file]));
            assert_eq!(desk.text(&d, "name"), "report.typ");
            assert_eq!(desk.text(&d, "source"), "= Report\n\nBody.\n");
            assert_eq!(
                desk.text(&d, "written"),
                "= Report\n\nBody.\n",
                "a document opened from a file is as written"
            );
            let documents = desk.records(&desk.lib, "documents");
            assert_eq!(documents.len(), 1, "it is the library's one document");
        }

        phase a_document_is_saved_as_the_text_it_holds_and_exported_as_its_pdf;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            let saved = match desk.call("save_file", vec![Value::resource(&d)]) {
                InvokeOutcome::Done(Value::File(file)) => file,
                other => panic!("a save answers a file: {other:?}"),
            };
            assert_eq!(saved.name, "Untitled.typ");
            assert_eq!(
                String::from_utf8_lossy(
                    &desk.device.bytes_of(&saved)
                ),
                desk.text(&d, "source"),
                "the file holds the document's source"
            );
            let pdf = match desk.call("export_pdf", vec![Value::resource(&d)]) {
                InvokeOutcome::Done(Value::File(file)) => file,
                other => panic!("an export answers a file: {other:?}"),
            };
            assert_eq!(pdf.name, "Untitled.pdf");
            assert_eq!(pdf.url(), pdf_url(), "the typeset's PDF");
        }

        phase a_page_s_words_are_read_whole_and_within_a_selection;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            let cells = match desk.call("page_words", vec![Value::resource(&d), Value::Int(0)]) {
                InvokeOutcome::Done(Value::List(cells)) => cells,
                other => panic!("a page's words answer a list: {other:?}"),
            };
            assert_eq!(cells.len(), 3, "three placed glyphs");
            assert_eq!(
                desk.words(&d, "page_text", vec![Value::Int(0)]),
                "Hi lower",
                "the whole page's words, a space between its lines"
            );
            assert_eq!(
                desk.words(
                    &d,
                    "selection_text",
                    vec![
                        Value::Int(0),
                        Value::List(vec![Value::Float(0.0), Value::Float(0.0)]),
                        Value::List(vec![Value::Float(1.0), Value::Float(0.03)]),
                    ],
                ),
                "Hi",
                "only the words inside the box"
            );
        }

        phase a_copy_asks_the_person_the_runtime_has;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            // A copy is an outside effect: a runtime with no one to ask refuses it, and a person's
            // press in a window takes the copy.
            let id = desk.app.action("copy_page");
            let out = desk
                .rt
                .invoke_action(
                    &me(),
                    (id.as_str(), vec![Value::resource(&d), Value::Int(0)]),
                )
                .unwrap();
            assert!(
                matches!(out, InvokeOutcome::Denied),
                "a copy with nobody to ask is refused: {out:?}"
            );
        }

        phase a_document_leaves_the_workspace;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            assert_eq!(desk.records(&desk.lib, "documents").len(), 1);
            desk.call(
                "close_document",
                vec![Value::resource(&desk.lib), Value::resource(&d)],
            );
            assert!(
                desk.records(&desk.lib, "documents").is_empty(),
                "a closed document leaves the library"
            );
        }

        phase the_source_typesets_the_page_again_once_it_moves;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            let compiled = desk.engine.inputs_of("compile").len();
            desk.call("typeset_if_stale", vec![Value::resource(&d)]);
            assert_eq!(
                desk.engine.inputs_of("compile").len(),
                compiled,
                "a source that did not move is not typeset again"
            );
            let window = desk.window(&d);
            let source = of_kind(window.tree(), "ui.CodeEditor")
                .into_iter()
                .next()
                .expect("the source is edited in a code editor");
            window
                .edit(&source.key, &Value::text("= Rewritten\n\nNew words.\n"))
                .expect("the source takes the edit");
            assert_eq!(desk.text(&d, "source"), "= Rewritten\n\nNew words.\n");
            desk.call("typeset_if_stale", vec![Value::resource(&d)]);
            let asked = desk.engine.inputs_of("compile");
            assert_eq!(
                asked.len(),
                compiled + 1,
                "a source the person changed is typeset again"
            );
            assert!(
                asked.last().expect("an ask").contains("Rewritten"),
                "the typeset reads the words the person wrote: {:?}",
                asked.last()
            );
            assert_eq!(desk.text(&d, "typeset"), desk.text(&d, "source"));
        }

        phase an_export_typesets_the_live_source_before_the_pdf_is_pulled;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            let compiled = desk.engine.inputs_of("compile").len();
            let window = desk.window(&d);
            let source = of_kind(window.tree(), "ui.CodeEditor")
                .into_iter()
                .next()
                .expect("the source is edited in a code editor");
            window
                .edit(&source.key, &Value::text("= Live\n\nExported at once.\n"))
                .expect("the source takes the edit");
            let pdf = match desk.call("export_pdf", vec![Value::resource(&d)]) {
                InvokeOutcome::Done(Value::File(file)) => file,
                other => panic!("an export answers a file: {other:?}"),
            };
            let asked = desk.engine.inputs_of("compile");
            assert_eq!(
                asked.len(),
                compiled + 1,
                "the export typesets the source the person sees first"
            );
            assert!(
                asked.last().expect("an ask").contains("Exported at once"),
                "it typesets the live words: {:?}",
                asked.last()
            );
            assert_eq!(pdf.name, "Untitled.pdf");
            assert_eq!(pdf.url(), pdf_url(), "the PDF the export typeset");
        }

        phase an_empty_document_says_it_lays_out_no_pages;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            desk.engine.answer.borrow_mut().pages = Vec::new();
            desk.call("typeset", vec![Value::resource(&d)]);
            assert!(desk.records(&d, "pages").is_empty());
            let window = desk.window(&d);
            let empties = of_kind(window.tree(), "ui.EmptyState");
            assert!(
                empties
                    .iter()
                    .any(|node| text_prop(node, "title") == "This document lays out no pages"),
                "the page column says the document is empty: {:?}",
                empties
                    .iter()
                    .map(|n| text_prop(n, "title"))
                    .collect::<Vec<_>>()
            );
        }

        phase the_window_shows_the_source_the_page_and_what_a_person_can_do;
        {
            let desk = Desk::new();
            let d = desk.new_document();
            desk.call("draw_thumb", vec![Value::resource(&d)]);
            desk.call("draw_thumb", vec![Value::resource(&d)]);
            let window = desk.window(&d);
            let tree = window.tree();
            let sources = of_kind(tree, "ui.CodeEditor");
            assert_eq!(sources.len(), 1, "the source is edited in a code editor");
            let names = of_kind(tree, "ui.EditableLabel");
            assert_eq!(names.len(), 1, "the document's name is edited where it stands");
            assert_eq!(
                text_prop(names[0], "label"),
                "Document name",
                "the name's field says what it is"
            );
            let overlays = of_kind(tree, "ui.Drawing");
            assert!(
                overlays.len() >= 2,
                "each page carries the selection overlay over it: {}",
                overlays.len()
            );
        }
    }

    /// Fires the window's own clocks until it has nothing left to ask, as a shown window's frames
    /// do: each tick draws one page, and the clock stands only while a page is owed.
    fn settle_clock(window: &mut ViewInstance) {
        window.poll_patches().expect("the window draws");
        for _ in 0..80 {
            let Some(timer) = of_kind(window.tree(), "ui.Timer")
                .first()
                .map(|node| node.key.clone())
            else {
                return;
            };
            window.fire(&timer, "tick").expect("the clock strikes");
            window.poll_patches().expect("the window draws");
        }
        panic!("the window's clock settles");
    }

    /// Every widget the window lays out of `kind`, by its box, tallest first.
    #[cfg(target_os = "linux")]
    fn boxes_of(harness: &ui::headless::Driver, kind: &str) -> Vec<(f64, f64, f64, f64)> {
        let mut boxes: Vec<(f64, f64, f64, f64)> = harness
            .inspection()
            .root
            .nodes()
            .into_iter()
            .filter(|node| node.widget == kind && node.rect[2] > 0.0 && node.rect[3] > 0.0)
            .map(|node| {
                let [x, y, w, h] = node.rect;
                (x, y, x + w, y + h)
            })
            .collect();
        boxes.sort_by(|a, b| (b.3 - b.1).total_cmp(&(a.3 - a.1)));
        boxes
    }

    /// What the window lays out, for a box it did not find: each widget with a box of its own.
    #[cfg(target_os = "linux")]
    fn laid_out(harness: &ui::headless::Driver) -> String {
        harness
            .inspection()
            .root
            .nodes()
            .into_iter()
            .filter(|node| node.rect[2] > 0.0 && node.rect[3] > 0.0)
            .map(|node| format!("{} {:?}", node.widget, node.rect))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The box the first page is drawn in, as the window lays it out: the tallest picture.
    #[cfg(target_os = "linux")]
    fn page_box(harness: &ui::headless::Driver) -> (f64, f64, f64, f64) {
        boxes_of(harness, "Image")
            .first()
            .copied()
            .unwrap_or_else(|| panic!("the window draws the page: {}", laid_out(harness)))
    }

    /// The box the first page's words are selected in, as the window lays it out.
    #[cfg(target_os = "linux")]
    fn words_box(harness: &ui::headless::Driver) -> (f64, f64, f64, f64) {
        boxes_of(harness, "Drawing")
            .first()
            .copied()
            .unwrap_or_else(|| panic!("the window draws the words' box: {}", laid_out(harness)))
    }

    /// A wide window on one page, with the real window's layout: the document made through the
    /// app's own action, shown alone (`alone`) or beside its source.
    #[cfg(target_os = "linux")]
    fn laid_out_window(
        alone: bool,
    ) -> (
        tilolang_tilo::instance::Instance,
        ui::headless::Driver,
        ResourceRef,
        Engine,
    ) {
        window_over(
            tilolang_tilo::resources::ResourceStore::in_memory(),
            None,
            alone,
            (1280, 800),
            None,
            None,
        )
    }

    /// Turns the document to the page at `at` (counting from 0) through its own action, as the
    /// rail does, so the window that opens next opens on it.
    #[cfg(target_os = "linux")]
    fn turn_before_opening(
        runtime: &tilolang_runtime::Runtime,
        call: &dyn Fn(&str, Vec<Value>) -> Value,
        turn_to: &str,
        d: &ResourceRef,
        at: usize,
    ) {
        let pages = match runtime.read(d, "pages").expect("the document's pages") {
            Value::List(pages) => pages,
            other => panic!("the document's pages read as {other:?}"),
        };
        let Some(Value::Ref(page)) = pages.get(at) else {
            panic!("the document lays out page {}", at.saturating_add(1));
        };
        call(
            turn_to,
            vec![Value::resource(d), Value::resource(page.target.as_ref())],
        );
    }

    /// A window of the app over `store`, on `document` (`None` makes one through the app's own
    /// action), shown alone (`alone`) or beside its source. Each call is a window of its own: its
    /// runtime, its view state and its pictures.
    #[cfg(target_os = "linux")]
    fn window_over(
        store: tilolang_tilo::resources::ResourceStore,
        document: Option<ResourceRef>,
        alone: bool,
        viewport: (u32, u32),
        opened_at: Option<usize>,
        pages: Option<Vec<(String, f64, f64)>>,
    ) -> (
        tilolang_tilo::instance::Instance,
        ui::headless::Driver,
        ResourceRef,
        Engine,
    ) {
        use tilolang_runtime::Actor;
        use tilolang_tilo::host::RootView;
        use tilolang_tilo::instance::{Config, Instance, Mode};
        use tilolang_tilo::names::Installed;

        const APP: &str = "so.tilo.typst-editor";
        const EXCHANGES: usize = 16;

        let engine = Engine::default();
        if let Some(pages) = pages {
            engine.answer.borrow_mut().pages = pages;
        }
        let device = engine.clone();
        let files = Files::default();
        let (app_end, window_end) = tilo_render_protocol::patch::local::pair();
        let mut instance = Instance::new(
            Config {
                app: APP.to_owned(),
                me: "ada".into(),
                mode: Mode::Live,
                device: None,
                store,
                root: RootView::default(),
                sink: None,
                link_home: None,
            },
            Rc::new(
                StaticPlatform::with_loader(move |host| {
                    host.runtime()
                        .set_engine(DeviceEngine::new(device.clone(), &files));
                    host.load_builtin(SOURCE, IDS).expect("the Typst package");
                    0
                })
                .with_now("2026-12-15T09:00:00Z"),
            ),
            Rc::new(Installed),
            Box::new(app_end),
        );
        instance.sync();
        let ada = Actor::from(tilolang_runtime::ids::MemberId::person("ada"));
        let host = instance.host().expect("the window opened");
        let id = |name: &str| {
            host.package(APP)
                .expect("the Typst package")
                .meta
                .actions
                .iter()
                .find(|action| action.name == name)
                .unwrap_or_else(|| panic!("the app declares {name}"))
                .id
                .clone()
        };
        let call = |action: &str, args: Vec<Value>| match host
            .runtime()
            .invoke_action(&ada, (action, args))
            .unwrap_or_else(|why| panic!("{action}: {why}"))
        {
            InvokeOutcome::Done(value) => value,
            other => panic!("{action} is done: {other:?}"),
        };
        let d = if let Some(shown) = document {
            shown
        } else {
            let root = host.root_of(APP).expect("the app's root");
            let Value::Ref(made) = call(&id("new_document"), vec![Value::resource(&root)]) else {
                panic!("a new document is made");
            };
            Rc::unwrap_or_clone(made.target)
        };
        // The page the person last turned to, before the window opens on it.
        if let Some(at) = opened_at {
            turn_before_opening(host.runtime(), &call, &id("turn_to"), &d, at);
        }
        // What the person's press made opens: the document's page window.
        instance.opens_what_it_made(0, tilolang_tilo::naming::resource_id(APP, &d.id_string()));
        instance.show_ran();
        if alone {
            let preview = id("preview_view");
            call(&preview, vec![Value::resource(&d)]);
        }
        instance.sync();
        let window = tilo_app_window::AppWindow::new(Box::new(window_end), Vec::new());
        let mut theme = tilo_ui_base::Theme::light();
        theme.reduce_motion = true;
        let mut harness = ui::headless::Driver::new_with_theme(
            ui::State::new(),
            Box::new(window),
            viewport,
            theme,
        );
        harness.send(&ui::winit::event::WindowEvent::Focused(true));
        harness.present_in_window_bar();
        harness.host_window_controls();
        crate::common::exchange_driver(&mut instance, &mut harness, EXCHANGES);
        (instance, harness, d, engine)
    }

    /// Lets the window draw its pages through its own clock: each page's picture arrives from the
    /// timer the view shows while it waits for one, as it does in a shown window.
    #[cfg(target_os = "linux")]
    fn draw_through_the_window(
        instance: &mut tilolang_tilo::instance::Instance,
        harness: &mut ui::headless::Driver,
    ) -> usize {
        for _ in 0..300 {
            crate::common::exchange_driver(instance, harness, 4);
            let _ = harness.poll_frame();
            crate::common::exchange_driver(instance, harness, 4);
            if !waits_for_a_picture(harness) {
                return boxes_of(harness, "Image").len();
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the window draws its pages: {}", laid_out(harness));
    }

    /// Whether the window still shows the clock that asks for a page's picture. A timer has no
    /// box of its own, so the inspection's nodes are read whole rather than by what stands drawn.
    #[cfg(target_os = "linux")]
    fn waits_for_a_picture(harness: &ui::headless::Driver) -> bool {
        harness
            .inspection()
            .root
            .nodes()
            .into_iter()
            .any(|node| node.widget == "Timer")
    }

    /// The widths the window asked the engine for its pages at, in the order it asked.
    #[cfg(target_os = "linux")]
    fn drawn_widths(engine: &Engine) -> Vec<i64> {
        engine
            .inputs_of("picture")
            .iter()
            .map(|input| width_of(input))
            .collect()
    }

    /// The window lays the page out at the page's own shape: a wide window on the page alone
    /// draws a page, not a 48 px bar, and the page stands inside the column it is drawn in.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_in_a_wide_window_keeps_the_pages_shape() {
        let (mut instance, mut harness, d, _engine) = laid_out_window(true);
        draw_through_the_window(&mut instance, &mut harness);
        let host = instance.host().expect("the window");
        let pages = match host
            .runtime()
            .read(&d, "pages")
            .expect("the document's pages")
        {
            Value::List(pages) => pages,
            other => panic!("the document's pages read as {other:?}"),
        };
        let Some(Value::Ref(page)) = pages.first() else {
            panic!("the document lays out a page");
        };
        let height = match host
            .runtime()
            .read(&page.target, "height")
            .expect("its height")
        {
            Value::Float(height) => height,
            other => panic!("a page's height reads as {other:?}"),
        };
        let width = match host
            .runtime()
            .read(&page.target, "width")
            .expect("its width")
        {
            Value::Float(width) => width,
            other => panic!("a page's width reads as {other:?}"),
        };
        let (x0, y0, x1, y1) = page_box(&harness);
        assert!(
            y1 - y0 > 48.0 + 1.0,
            "the page is drawn as a page, taller than the 48 px a sheet holding only a drawing \
             without a height takes: {}",
            laid_out(&harness)
        );
        assert!(
            ((y1 - y0) - (x1 - x0) * (height / width)).abs() < 1.0,
            "the page keeps its shape {height}/{width}: {}",
            laid_out(&harness)
        );
        assert!(
            x0 >= 0.0 && x1 <= 1280.0,
            "at the default zoom the page stands inside its column: {}",
            laid_out(&harness)
        );
        let (wx0, wy0, wx1, wy1) = words_box(&harness);
        assert!(
            (wx0 - x0).abs() < 1.0
                && (wy0 - y0).abs() < 1.0
                && (wx1 - x1).abs() < 1.0
                && (wy1 - y1).abs() < 1.0,
            "the words are selected in the box the page is drawn in: {}",
            laid_out(&harness)
        );
    }

    /// Presses what reads `name` with the pointer, at the middle of where it is drawn.
    #[cfg(target_os = "linux")]
    fn press(
        instance: &mut tilolang_tilo::instance::Instance,
        harness: &mut ui::headless::Driver,
        name: &str,
    ) {
        let id = harness
            .a11y_node_named(name)
            .unwrap_or_else(|| panic!("the window draws {name}: {}", laid_out(harness)));
        let at = harness
            .a11y_nodes()
            .into_iter()
            .find(|(node, _)| *node == id)
            .and_then(|(_, node)| node.bounds())
            .unwrap_or_else(|| panic!("{name} stands somewhere: {}", laid_out(harness)));
        harness.click_at(at.x0.midpoint(at.x1), at.y0.midpoint(at.y1));
        crate::common::exchange_driver(instance, harness, 16);
    }

    /// Where the window draws what reads `name`, as the accessibility tree bounds it.
    #[cfg(target_os = "linux")]
    fn bounds_of(harness: &ui::headless::Driver, name: &str) -> (f64, f64, f64, f64) {
        let id = harness
            .a11y_node_named(name)
            .unwrap_or_else(|| panic!("the window draws {name}: {}", laid_out(harness)));
        let bounds = harness
            .a11y_nodes()
            .into_iter()
            .find(|(node, _)| *node == id)
            .and_then(|(_, node)| node.bounds())
            .unwrap_or_else(|| panic!("{name} stands somewhere: {}", laid_out(harness)));
        (bounds.x0, bounds.y0, bounds.x1, bounds.y1)
    }

    /// The width a box stands at, in whole pixels: what a page is drawn at, as the engine was
    /// asked for it.
    #[cfg(target_os = "linux")]
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a page's width on screen is whole pixels, and a box is measured in them"
    )]
    fn width_of_box(box_: (f64, f64, f64, f64)) -> i64 {
        (box_.2 - box_.0).round() as i64
    }

    /// What the window's foot reads of how its pages show: "Fit width" while they fill its
    /// column, else the percent its zoom stands at.
    #[cfg(target_os = "linux")]
    fn readout(harness: &ui::headless::Driver) -> String {
        harness
            .a11y_nodes()
            .into_iter()
            .filter_map(|(_, node)| node.label().map(str::to_owned))
            .find(|words| words == "Fit width" || words.ends_with('%'))
            .unwrap_or_else(|| panic!("the foot says how the pages show: {}", laid_out(harness)))
    }

    /// Two windows of one person over one document, each over its own runtime, keep their own fit
    /// and zoom: fitting or zooming in one draws nothing for the other and changes nothing it
    /// reads, and each draws its pages at its own column's width.
    #[cfg(target_os = "linux")]
    #[test]
    fn two_windows_keep_their_own_fit_and_zoom() {
        use tilolang_tilo::resources::ResourceStore;
        let store = ResourceStore::in_memory();
        let (mut first, mut first_harness, d, first_engine) =
            window_over(store.clone(), None, false, (1280, 800), None, None);
        let (mut second, mut second_harness, _same, second_engine) =
            window_over(store, Some(d), false, (1280, 800), None, None);
        draw_through_the_window(&mut first, &mut first_harness);
        draw_through_the_window(&mut second, &mut second_harness);
        assert_eq!(
            readout(&first_harness),
            "Fit width",
            "a new document opens fitted to its window's column"
        );
        assert_eq!(readout(&second_harness), "Fit width");
        let (fx0, _, fx1, _) = page_box(&first_harness);
        let (sx0, _, sx1, _) = page_box(&second_harness);
        assert!(
            ((fx1 - fx0) - (sx1 - sx0)).abs() < 1.0,
            "both windows fit the same column: {} and {}: {}",
            fx1 - fx0,
            sx1 - sx0,
            laid_out(&first_harness)
        );
        assert_eq!(
            drawn_widths(&first_engine).last().copied(),
            Some(694),
            "the first window drew its pages at its column's width, not the window's"
        );
        let second_asks = drawn_widths(&second_engine).len();

        press(&mut first, &mut first_harness, "Zoom in");
        draw_through_the_window(&mut first, &mut first_harness);
        let zoomed = readout(&first_harness);
        assert!(
            zoomed.ends_with('%'),
            "the window the person zoomed says its zoom: {zoomed}"
        );
        assert_eq!(
            readout(&second_harness),
            "Fit width",
            "the other window still fits its own column: the zoom is this window's"
        );
        assert_eq!(
            drawn_widths(&second_engine).len(),
            second_asks,
            "the other window drew nothing again for the first window's zoom"
        );
        let (zx0, _, zx1, _) = page_box(&second_harness);
        assert!(
            ((zx1 - zx0) - (sx1 - sx0)).abs() < 1.0,
            "the other window's page stands where it stood: {} against {}",
            zx1 - zx0,
            sx1 - sx0
        );
    }

    /// Zoom in never narrows a page, even past the old 2400 cap: a page fitted in a window wider
    /// than that still widens a step, as stepping out of a fit narrows it.
    #[cfg(target_os = "linux")]
    #[test]
    fn zoom_in_never_narrows_a_page_wider_than_2400() {
        use tilolang_tilo::resources::ResourceStore;
        let (mut instance, mut harness, _d, _engine) = window_over(
            ResourceStore::in_memory(),
            None,
            true,
            (2560, 1200),
            None,
            None,
        );
        draw_through_the_window(&mut instance, &mut harness);
        let (ax0, _, ax1, _) = page_box(&harness);
        let fitted = ax1 - ax0;
        assert!(
            fitted > 2400.0,
            "the page is fitted wider than the old cap: {fitted}: {}",
            laid_out(&harness)
        );
        press(&mut instance, &mut harness, "Zoom in");
        draw_through_the_window(&mut instance, &mut harness);
        let (bx0, _, bx1, _) = page_box(&harness);
        assert!(
            (bx1 - bx0) > fitted,
            "zoom in widens the page past 2400 rather than narrowing it: {} over {fitted}: {}",
            bx1 - bx0,
            laid_out(&harness)
        );
    }

    /// A page is never drawn past the cap, and a page fitted wider than the cap is its own
    /// ceiling: Zoom in widens a page up to the cap and no further, and never narrows one.
    #[cfg(target_os = "linux")]
    #[test]
    fn zoom_stops_at_the_drawing_cap() {
        use tilolang_tilo::resources::ResourceStore;
        let (mut instance, mut harness, _d, engine) = window_over(
            ResourceStore::in_memory(),
            None,
            true,
            (2560, 1200),
            None,
            None,
        );
        draw_through_the_window(&mut instance, &mut harness);
        for _ in 0..20 {
            press(&mut instance, &mut harness, "Zoom in");
        }
        draw_through_the_window(&mut instance, &mut harness);
        // The page and its picture stop at the width its shape is decoded at: the window keeps no
        // side of a picture past 4096, so an A4 page drawn wider would only be stretched.
        let shape_cap = 4096 * 595 / 842;
        let (x0, _, x1, _) = page_box(&harness);
        let widest = width_of_box((x0, 0.0, x1, 0.0));
        assert_eq!(
            widest,
            shape_cap,
            "the page stops at the width its shape is decoded at: {}",
            laid_out(&harness)
        );
        assert_eq!(
            drawn_widths(&engine).last().copied(),
            Some(shape_cap),
            "no picture is drawn past the shape's bound: {:?}",
            drawn_widths(&engine)
        );
        assert!(
            drawn_widths(&engine)
                .iter()
                .all(|width| *width <= shape_cap),
            "every picture is drawn within the shape's bound: {:?}",
            drawn_widths(&engine)
        );

        // A window whose column is wider than the shape's bound: the fit is the ceiling, so Zoom
        // in neither narrows the page nor grows it, and the picture stays at its shape's bound.
        let (mut wide, mut wide_harness, _d, wide_engine) = window_over(
            ResourceStore::in_memory(),
            None,
            true,
            (4800, 1200),
            None,
            None,
        );
        draw_through_the_window(&mut wide, &mut wide_harness);
        let (fx0, _, fx1, _) = page_box(&wide_harness);
        let fitted = fx1 - fx0;
        assert!(
            width_of_box((fx0, 0.0, fx1, 0.0)) > shape_cap,
            "the column is wider than the shape's bound: {fitted}"
        );
        press(&mut wide, &mut wide_harness, "Zoom in");
        draw_through_the_window(&mut wide, &mut wide_harness);
        let (gx0, _, gx1, _) = page_box(&wide_harness);
        assert!(
            ((gx1 - gx0) - fitted).abs() < 1.0,
            "past the cap, Zoom in keeps the page at its fit: {} against {fitted}: {}",
            gx1 - gx0,
            laid_out(&wide_harness)
        );
        assert_eq!(
            drawn_widths(&wide_engine).last().copied(),
            Some(shape_cap),
            "and the picture stays at the width its shape is decoded at: {:?}",
            drawn_widths(&wide_engine)
        );
    }

    /// Presses the button the window draws as `label` and lets its clock settle.
    fn press_clock(window: &mut ViewInstance, label: &str) {
        let key = of_kind(window.tree(), "ui.Button")
            .into_iter()
            .find(|button| button.props.get("label").and_then(Value::as_text) == Some(label))
            .unwrap_or_else(|| panic!("the window offers {label}"))
            .key
            .clone();
        window.fire(&key, "press").expect("the press runs");
        settle_clock(window);
    }

    /// Types into the window's source editor, as a person at the keyboard does: the editor is
    /// clicked at the first line and the words are typed there.
    #[cfg(target_os = "linux")]
    fn type_into_the_source(
        instance: &mut tilolang_tilo::instance::Instance,
        harness: &mut ui::headless::Driver,
        words: &str,
    ) {
        let (x0, y0, _, _) = boxes_of(harness, "CodeEditor")
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("the window edits the source: {}", laid_out(harness)));
        harness.click_at(x0 + 60.0, y0 + 24.0);
        crate::common::exchange_driver(instance, harness, 8);
        harness.type_text(words);
        crate::common::exchange_driver(instance, harness, 8);
    }

    /// Runs the app's own action `action` on the document, as the workspace trigger would.
    #[cfg(target_os = "linux")]
    fn call_action(
        instance: &tilolang_tilo::instance::Instance,
        d: &ResourceRef,
        action: &str,
        mut args: Vec<Value>,
    ) {
        use tilolang_runtime::Actor;
        const APP: &str = "so.tilo.typst-editor";
        let host = instance.host().expect("the window");
        let id = host
            .package(APP)
            .expect("the Typst package")
            .meta
            .actions
            .iter()
            .find(|declared| declared.name == action)
            .unwrap_or_else(|| panic!("the app declares {action}"))
            .id
            .clone();
        args.insert(0, Value::resource(d));
        let ada = Actor::from(tilolang_runtime::ids::MemberId::person("ada"));
        host.runtime()
            .invoke_action(&ada, (id.as_str(), args))
            .unwrap_or_else(|why| panic!("{action}: {why}"));
    }

    /// A window on a document of eight short pages, drawn: short so that the first three stand
    /// in view at once, as they do for a person reading a page of a long document.
    #[cfg(target_os = "linux")]
    fn window_on_eight_pages() -> (
        tilolang_tilo::instance::Instance,
        ui::headless::Driver,
        ResourceRef,
        Engine,
    ) {
        window_on_eight_pages_from(None)
    }

    /// A window on the same eight short pages, opening on the page at `opened_at` (counting from
    /// 0), as the person last turned to it.
    #[cfg(target_os = "linux")]
    fn window_on_eight_pages_from(
        opened_at: Option<usize>,
    ) -> (
        tilolang_tilo::instance::Instance,
        ui::headless::Driver,
        ResourceRef,
        Engine,
    ) {
        use tilolang_tilo::resources::ResourceStore;
        let (mut instance, mut harness, d, engine) = window_over(
            ResourceStore::in_memory(),
            None,
            false,
            (1280, 800),
            opened_at,
            Some(
                (1..=8)
                    .map(|at| (format!("look-{at}"), 595.0, 200.0))
                    .collect(),
            ),
        );
        call_action(&instance, &d, "typeset", vec![]);
        draw_through_the_window(&mut instance, &mut harness);
        assert_eq!(
            boxes_of(&harness, "Image").len(),
            8,
            "the window draws every page: {}",
            laid_out(&harness)
        );
        (instance, harness, d, engine)
    }

    /// Typing into one page keeps every other page's picture: no frame of the window shows a page
    /// whose text did not change without the picture it already had.
    #[cfg(target_os = "linux")]
    #[test]
    fn typing_keeps_every_unchanged_pages_picture() {
        let (mut instance, mut harness, d, engine) = window_on_eight_pages();
        let before = engine.inputs_of("picture").len();
        type_into_the_source(&mut instance, &mut harness, "x");
        // The typeset that follows the typing changes the second page's text, and no other.
        engine.answer.borrow_mut().pages[1].0 = "look-2-edited".to_owned();
        call_action(&instance, &d, "typeset", vec![]);
        // Every frame from the edit until the edited page is drawn again: the person's page keeps
        // its picture while it waits for the new one, and so does every page whose text changed.
        for frame in 0..200 {
            crate::common::exchange_driver(&mut instance, &mut harness, 1);
            let _ = harness.poll_frame();
            let drawn = boxes_of(&harness, "Image").len();
            assert_eq!(
                drawn,
                8,
                "every page keeps its picture on frame {frame}: {drawn} pictures: {}",
                laid_out(&harness)
            );
            let asked = engine.inputs_of("picture").len() > before;
            if asked && !waits_for_a_picture(&harness) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the edited page is drawn again: {}", laid_out(&harness));
    }

    /// Typing a page into a scrolled document leaves the scroll where the person left it: the
    /// column is as long on every frame as it was, so nothing jumps under them.
    #[cfg(target_os = "linux")]
    #[test]
    fn typing_keeps_the_scroll_where_the_person_left_it() {
        let (mut instance, mut harness, d, engine) = window_on_eight_pages();
        harness.hover_at(400.0, 400.0);
        for _ in 0..6 {
            harness.scroll(0.0, -8.0);
            crate::common::exchange_driver(&mut instance, &mut harness, 4);
        }
        // The page the person sees at the top of the column: its place is where the scroll stands.
        let visible = |harness: &ui::headless::Driver| {
            boxes_of(harness, "Image")
                .into_iter()
                .filter(|(_, y0, _, y1)| *y1 > 0.0 && *y0 < 800.0)
                .map(|(_, y0, _, _)| y0)
                .fold(f64::INFINITY, f64::min)
        };
        let scrolled = visible(&harness);
        assert!(
            scrolled < 200.0,
            "the person scrolled into the document: the top page starts at {scrolled}"
        );
        type_into_the_source(&mut instance, &mut harness, "x");
        engine.answer.borrow_mut().pages[2].0 = "look-3-edited".to_owned();
        call_action(&instance, &d, "typeset", vec![]);
        let before = engine.inputs_of("picture").len();
        for frame in 0..200 {
            crate::common::exchange_driver(&mut instance, &mut harness, 1);
            let _ = harness.poll_frame();
            let held = visible(&harness);
            assert!(
                (held - scrolled).abs() < 0.5,
                "the scroll stands where the person left it on frame {frame}: {held} from \
                 {scrolled}: {}",
                laid_out(&harness)
            );
            let asked = engine.inputs_of("picture").len() > before;
            if asked && !waits_for_a_picture(&harness) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the window draws its pages: {}", laid_out(&harness));
    }

    /// An edit that changes several pages draws the pages in view first: the first pictures the
    /// window asks for are the pages the person can see.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_edit_that_changes_several_pages_draws_the_pages_in_view_first() {
        let (mut instance, mut harness, d, engine) = window_on_eight_pages_from(Some(4));
        type_into_the_source(&mut instance, &mut harness, "x");
        for at in 0..8 {
            engine.answer.borrow_mut().pages[at].0 = format!("look-{at}-moved");
        }
        let before = engine.inputs_of("picture").len();
        call_action(&instance, &d, "typeset", vec![]);
        draw_through_the_window(&mut instance, &mut harness);
        let asked: Vec<i64> = engine.inputs_of("picture")[before..]
            .iter()
            .map(|ask| page_of(ask))
            .collect();
        assert_eq!(
            asked.len(),
            8,
            "every page is drawn at its new text: {asked:?}"
        );
        assert_eq!(
            &asked[..3],
            &[5, 6, 4],
            "the page the person turned to and its neighbours are drawn first: {asked:?}"
        );
        assert_eq!(
            asked.last().copied(),
            Some(1),
            "the pages furthest from it come last: {asked:?}"
        );
    }

    /// Whether the window draws something that reads `label`.
    #[cfg(target_os = "linux")]
    fn draws(harness: &ui::headless::Driver, label: &str) -> bool {
        harness
            .a11y_nodes()
            .into_iter()
            .any(|(_, node)| node.label() == Some(label))
    }

    /// The page column scrolls under the preview's foot instead of growing the pane: with pages
    /// taller than the 800 px window, the page counter, the zoom readout and the fit control stand
    /// inside the window, and the pages move under them.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_previews_foot_stands_inside_the_window() {
        let (mut instance, mut harness, _d, _engine) = laid_out_window(false);
        draw_through_the_window(&mut instance, &mut harness);
        let (fx0, fy0, _, fy1) = bounds_of(&harness, "Fit width");
        assert!(
            fy0 >= 0.0 && fy1 <= 800.0 && fx0 >= 0.0,
            "the fit control stands inside the window: {fx0}..{fy1} in 1280x800: {}",
            laid_out(&harness)
        );
        let (_, py0, _, py1) = page_box(&harness);
        assert!(
            (0.0..800.0).contains(&py0),
            "the first page starts inside the window: {py0}: {}",
            laid_out(&harness)
        );
        assert!(
            py1 > 800.0,
            "the page runs past the window's bottom, so the column must scroll under the foot: \
             its bottom is {py1}: {}",
            laid_out(&harness)
        );
        // The wheel over the column scrolls the pages under the foot, which stays where it stands.
        harness.hover_at(400.0, 300.0);
        for _ in 0..3 {
            harness.scroll(0.0, -3.0);
            crate::common::exchange_driver(&mut instance, &mut harness, 16);
        }
        let (_, moved, _, _) = page_box(&harness);
        assert!(
            moved < py0,
            "the column scrolls the pages up, from {py0} to {moved}: {}",
            laid_out(&harness)
        );
        let (_, fy0, _, fy1) = bounds_of(&harness, "Fit width");
        assert!(
            fy0 >= 0.0 && fy1 <= 800.0,
            "the foot stays inside the window as the pages move: {}..{fy1}: {}",
            fy0,
            laid_out(&harness)
        );
    }

    /// The thumbnails' rail takes its room from the fitted page: a zoom out of the fit narrows the
    /// page there too, because the step starts from the page's own width.
    #[cfg(target_os = "linux")]
    #[test]
    fn zooming_out_of_a_fit_with_the_thumbnails_open_narrows_the_page() {
        let (mut instance, mut harness, _d, _engine) = laid_out_window(false);
        press(&mut instance, &mut harness, "The pages' thumbnails");
        draw_through_the_window(&mut instance, &mut harness);
        let (rail_x0, _, rail_x1, _) = page_box(&harness);
        let with_rail = rail_x1 - rail_x0;
        assert!(
            rail_x1 <= 758.0,
            "the fitted page stands inside the column the rail leaves: {}",
            laid_out(&harness)
        );
        press(&mut instance, &mut harness, "Zoom out");
        draw_through_the_window(&mut instance, &mut harness);
        let (x0, _, x1, _) = page_box(&harness);
        assert!(
            (x1 - x0) < with_rail,
            "zooming out of a fit narrows the page, also with the thumbnails open: {} px, not \
             under the fit's {with_rail}: {}",
            x1 - x0,
            laid_out(&harness)
        );
        assert!(
            x0 >= 0.0 && x1 <= 758.0,
            "a page zoomed out of its fit does not spill past the column: {}",
            laid_out(&harness)
        );
    }

    /// Fit width fits a page to the column it stands in: a document opens fitted, its picture
    /// drawn at the column's width rather than the window's, and it fills the window's column
    /// when the page is shown alone, without a second press.
    #[cfg(target_os = "linux")]
    #[test]
    fn fit_width_fills_the_room_the_window_gives_the_page() {
        let (mut instance, mut harness, _d, engine) = laid_out_window(false);
        draw_through_the_window(&mut instance, &mut harness);
        let (x0, y0, x1, y1) = page_box(&harness);
        let (wx0, wy0, wx1, wy1) = words_box(&harness);
        assert!(
            (wx0 - x0).abs() < 1.0
                && (wy0 - y0).abs() < 1.0
                && (wx1 - x1).abs() < 1.0
                && (wy1 - y1).abs() < 1.0,
            "the words are selected in the box the page is drawn in: {}",
            laid_out(&harness)
        );
        assert_eq!(
            readout(&harness),
            "Fit width",
            "a new document opens fitted"
        );
        assert!(
            (x0 - 24.0).abs() < 1.0 && (x1 - 718.0).abs() < 1.0,
            "the fitted page fills the column inside its gutter, before the source: {}",
            laid_out(&harness)
        );
        let beside = x1 - x0;
        assert_eq!(
            drawn_widths(&engine).last().copied(),
            Some(694),
            "the picture is drawn at the column's width, not the window's"
        );

        // The page alone follows the room the window gives it, without another press.
        press(&mut instance, &mut harness, "The page");
        draw_through_the_window(&mut instance, &mut harness);
        let (x0, _, x1, _) = page_box(&harness);
        assert!(
            x1 - x0 > beside + 100.0,
            "a fitted page follows the layout: it stands {} px wide alone, over {beside} beside \
             the source: {}",
            x1 - x0,
            laid_out(&harness)
        );
        assert!(
            (x0 - 24.0).abs() < 1.0 && x1 <= 1257.0,
            "a fitted page stands inside the window, one gutter in: {}",
            laid_out(&harness)
        );
        assert_eq!(
            drawn_widths(&engine).last().copied(),
            Some(1216),
            "shown alone it draws at the window's column's width"
        );
    }

    /// A fitted window redraws its pages when it grows: the view asks the engine again at the
    /// room it now has, and the page is drawn there rather than the old picture stretched.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_fitted_window_redraws_its_pages_when_it_grows() {
        let (mut instance, mut harness, _d, engine) = laid_out_window(false);
        draw_through_the_window(&mut instance, &mut harness);
        let (_, _, before, _) = page_box(&harness);
        harness
            .resize((1600, 800))
            .expect("the window lays out wider");
        crate::common::exchange_driver(&mut instance, &mut harness, 16);
        draw_through_the_window(&mut instance, &mut harness);
        let (x0, _, x1, _) = page_box(&harness);
        let asked = drawn_widths(&engine);
        assert!(
            asked.last().copied().unwrap_or(0) > 694,
            "the grown window asked for its pages at the room it has now: {asked:?}"
        );
        assert_eq!(
            asked.last().copied(),
            Some(width_of_box((x0, 0.0, x1, 0.0))),
            "the page the window shows is the one it asked for: {asked:?}"
        );
        assert!(
            x1 > before,
            "the fitted page grew with the window: {x1} over {before}"
        );
    }

    /// A page a person zooms in stands wider than the column it is shown in, which scrolls
    /// sideways to its right part; zoom steps from the width the page stands at, the page is
    /// drawn again at the new width, and the readout says that width.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_zoomed_page_stands_wider_than_the_column() {
        let (mut instance, mut harness, _d, engine) = laid_out_window(false);
        // The document opens fitted: its page stands at its column's room.
        draw_through_the_window(&mut instance, &mut harness);
        let (fx0, _, fx1, _) = page_box(&harness);
        let fitted = fx1 - fx0;
        // Zoom in from the fit widens the page a step, and it is drawn at the width it stands at.
        press(&mut instance, &mut harness, "Zoom in");
        draw_through_the_window(&mut instance, &mut harness);
        let (ix0, _, ix1, _) = page_box(&harness);
        let once = ix1 - ix0;
        assert!(
            once > fitted,
            "zoom in from a fitted page widens it: {once} px, over the fit's {fitted}: {}",
            laid_out(&harness)
        );
        assert_eq!(
            drawn_widths(&engine).last().copied(),
            Some(width_of_box((ix0, 0.0, ix1, 0.0))),
            "the zoomed page is drawn at the width it stands at, not stretched"
        );
        // Fitted again, Zoom out narrows it.
        press(&mut instance, &mut harness, "Fit width");
        draw_through_the_window(&mut instance, &mut harness);
        press(&mut instance, &mut harness, "Zoom out");
        draw_through_the_window(&mut instance, &mut harness);
        let (ox0, _, ox1, _) = page_box(&harness);
        assert!(
            (ox1 - ox0) < fitted,
            "zoom out from a fitted page narrows it: {} px, not under the fit's {fitted}: {}",
            ox1 - ox0,
            laid_out(&harness)
        );
        press(&mut instance, &mut harness, "Zoom in");
        press(&mut instance, &mut harness, "Zoom in");
        press(&mut instance, &mut harness, "Zoom in");
        draw_through_the_window(&mut instance, &mut harness);
        let (x0, y0, x1, y1) = page_box(&harness);
        let wide = x1 - x0;
        assert!(
            wide > once,
            "each zoom in goes a step wider: {wide} px, over {once}: {}",
            laid_out(&harness)
        );
        assert!(
            wide > 758.0,
            "the page a person zooms in stands wider than the column: {}",
            laid_out(&harness)
        );
        let (wx0, wy0, wx1, wy1) = words_box(&harness);
        assert!(
            (wx0 - x0).abs() < 1.0
                && (wy0 - y0).abs() < 1.0
                && (wx1 - x1).abs() < 1.0
                && (wy1 - y1).abs() < 1.0,
            "the words are selected in the box the page is drawn in zoomed: {}",
            laid_out(&harness)
        );

        // The readout says the width the page stands at.
        let percent = (wide * 100.0 / 794.0).round();
        assert!(
            draws(&harness, &format!("{percent}%")),
            "the zoom reads the width the page stands at ({wide} px, {percent}%): {}",
            laid_out(&harness)
        );

        // The column scrolls sideways to the page's right part, where a press lands on the page.
        harness.send(&ui::winit::event::WindowEvent::CursorMoved {
            device_id: ui::winit::event::DeviceId::dummy(),
            position: ui::winit::dpi::PhysicalPosition::new(400.0, 300.0),
        });
        harness.scroll(-2.0, 0.0);
        crate::common::exchange_driver(&mut instance, &mut harness, 16);
        let (scrolled, _, _, _) = words_box(&harness);
        assert!(
            scrolled < wx0,
            "the column scrolls sideways to the rest of the page: its words start at {scrolled}, \
             not {wx0}: {}",
            laid_out(&harness)
        );
        let (_, wy0, _, _) = words_box(&harness);
        let y = wy0 + 40.0;
        harness.drag_at((700.0, y), (740.0, y));
        crate::common::exchange_driver(&mut instance, &mut harness, 16);
        assert!(
            draws(&harness, "Words selected"),
            "a press at the page's right edge, scrolled into reach, selects words: {}",
            laid_out(&harness)
        );
    }

    /// With the page alone, zoom out of its fit narrows it and zoom in widens it, each at the
    /// width the window then draws.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_alone_zooms_from_its_fit() {
        let (mut instance, mut harness, _d, engine) = laid_out_window(true);
        draw_through_the_window(&mut instance, &mut harness);
        let (ax0, _, ax1, _) = page_box(&harness);
        let alone = ax1 - ax0;
        assert_eq!(
            drawn_widths(&engine).last().copied(),
            Some(1216),
            "alone, the fitted page is drawn at the window's column's width"
        );
        press(&mut instance, &mut harness, "Zoom out");
        draw_through_the_window(&mut instance, &mut harness);
        let (bx0, _, bx1, _) = page_box(&harness);
        assert!(
            (bx1 - bx0) < alone,
            "with the page alone, zoom out narrows it: {} px, not under {alone}: {}",
            bx1 - bx0,
            laid_out(&harness)
        );
        press(&mut instance, &mut harness, "Zoom in");
        press(&mut instance, &mut harness, "Zoom in");
        draw_through_the_window(&mut instance, &mut harness);
        let (cx0, _, cx1, _) = page_box(&harness);
        assert!(
            (cx1 - cx0) > (bx1 - bx0),
            "with the page alone, zoom in widens it: {} px, not over {}: {}",
            cx1 - cx0,
            bx1 - bx0,
            laid_out(&harness)
        );
        assert_eq!(
            drawn_widths(&engine).last().copied(),
            Some(width_of_box((cx0, 0.0, cx1, 0.0))),
            "the widened page is drawn at its width"
        );
    }
}
