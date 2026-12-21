//! The Writer (`apps/tl/word-processor`) end to end: a document started from a template, its
//! words, tables, contents, page header and footer, a file opened into it and written out, and a
//! comment anchored to the words it is about.

#[cfg(test)]
mod cases {

    use crate::common::*;
    use tilolang_runtime::blob::FileValue;
    use tilolang_runtime::rich::RichValue;
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value};

    const SOURCE: &str = concat!(
        include_str!("../../../../apps/tl/word-processor/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/word-processor/views.tl"),
    );
    const DISCUSSION: &str = include_str!("../../../../apps/tl/discussion/app.tl");

    /// The workspace package, as far as these apps need it: their `use` of the people a
    /// workspace has. A stand-in carries the name the import names.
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

    /// The names the workspace's members go by, as the host reads them: a change the page records
    /// is stamped with the display name, not with the identity alone.
    struct Names;

    impl tilolang_runtime::NameHost for Names {
        fn name(&self, who: &tilolang_runtime::Actor) -> Option<String> {
            Some(match who.id() {
                "me" => "Ada".to_owned(),
                "ben" => "Ben".to_owned(),
                other => other.to_owned(),
            })
        }
    }

    /// Ben, the other member of the workspace.
    fn ben() -> tilolang_runtime::Actor {
        tilolang_runtime::Actor::from(tilolang_runtime::ids::MemberId::person("ben"))
    }

    struct Writer {
        rt: Runtime,
        app: App,
        discussion: App,
        doc: ResourceRef,
        device: Files,
    }

    impl Writer {
        fn new() -> Self {
            Self::with_store(ResourceStore::in_memory())
        }

        fn with_store(store: ResourceStore) -> Self {
            let authority = TestAuthority::new();
            let rt = Runtime::new(store, authority.clone()).unwrap();
            let device = Files::default();
            rt.set_blobs(device.clone());
            rt.set_clock(|| "2026-11-24T09:00:00Z".to_owned());
            rt.set_name_host(Names);
            let workspace = App::compile(WORKSPACE, &[]);
            workspace.load(&rt);
            let discussion = App::compile(DISCUSSION, &[workspace.meta().clone()]);
            discussion.load(&rt);
            rt.create_root("Comments")
                .expect("the discussion's root is the workspace's comments");
            let lock = tilolang::IdsLock::parse(include_str!(
                "../../../../apps/tl/word-processor/app.ids"
            ))
            .unwrap();
            let mut imports = vec![workspace.meta().clone(), discussion.meta().clone()];
            let source = tilolang::PackageSource::read_dir(
                &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../apps/tl/word-processor"),
            )
            .unwrap();
            let platform = platform_named(SOURCE, &imports);
            imports.extend(platform.clone());
            let app = App {
                platform,
                compiled: tilolang::compile_package_source(&source, &lock, &imports).unwrap(),
            };
            app.load(&rt);
            // The Writer the person installed may make its comments in the discussion.
            authority.trust(&Runtime::module_hash(&app.compiled.wasm));
            let doc = rt.create_root("Document").unwrap();
            Self {
                rt,
                app,
                discussion,
                doc,
                device,
            }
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

        /// An action of the Discussion app: what the page's threads are made in.
        fn discuss(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.discussion.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .unwrap_or_else(|error| panic!("{action}: {error:?}"))
        }

        /// Whether the app refuses `action` with these arguments, as a `require` does.
        fn refused(&self, action: &str, args: Vec<Value>) -> bool {
            let id = self.app.action(action);
            self.rt.invoke_action(&me(), (id.as_str(), args)).is_err()
        }

        fn text(&self, field: &str) -> String {
            match self.rt.read(&self.doc, field).unwrap() {
                Value::Text(text) => text,
                other => panic!("{field} reads {other:?}"),
            }
        }

        /// What the document says as Markdown, through the app's own read.
        fn markdown(&self) -> String {
            match self.call("read_content", vec![Value::resource(&self.doc)]) {
                InvokeOutcome::Done(Value::Text(text)) => text,
                other => panic!("read_content answers text: {other:?}"),
            }
        }

        fn body(&self) -> String {
            match self.rt.read(&self.doc, "body").unwrap() {
                Value::Rich(body) => body.written_text(),
                other => panic!("body reads {other:?}"),
            }
        }

        fn words(words: &str) -> Value {
            Value::Rich(RichValue::from_text(words))
        }

        fn window(&self) -> tilolang_runtime::ViewInstance {
            self.rt
                .open_view(
                    &me(),
                    &self.app.view("writer"),
                    vec![Value::resource(&self.doc)],
                )
                .unwrap()
        }
    }

    /// The paragraphs `paragraphs` as a rich text, for a gesture a rich-text editor reports: the
    /// words it made, with no marks of their own.
    fn wire_paragraphs(paragraphs: &[&str]) -> tilo_ui_graph::rich::RichText {
        tilo_ui_graph::rich::RichText {
            blocks: paragraphs
                .iter()
                .map(|text| tilo_ui_graph::rich::Block {
                    kind: "paragraph".to_owned(),
                    text: (*text).to_owned(),
                    ..tilo_ui_graph::rich::Block::default()
                })
                .collect(),
            embeds: Vec::new(),
            styles: std::collections::BTreeMap::new(),
        }
    }

    /// The gesture an editor makes when it shows `base` and its person leaves `now`.
    fn gesture(
        base: &tilo_ui_graph::rich::RichText,
        now: &[&str],
        record: bool,
    ) -> tilo_ui_graph::rich::RichEdits {
        tilo_ui_graph::rich::RichEdits {
            base: base.clone(),
            now: wire_paragraphs(now),
            record,
            accepted: false,
        }
    }

    fn title_input(view: &tilolang_runtime::ViewInstance) -> Option<String> {
        of_kind(view.tree(), "ui.TextInput")
            .into_iter()
            .find(|node| node.props.get("placeholder") == Some(&Value::text("Untitled Document")))
            .map(|node| node.key.clone())
    }

    #[test]
    fn preview_title() {
        let writer = Writer::new();
        let mut view = writer.window();
        let old = title_input(&view).unwrap();
        let editor = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
        view.edit(&old, &Value::text("First draft")).unwrap();
        view.poll_patches().unwrap();
        assert_eq!(writer.text("title"), "First draft");
        let base = tilolang_runtime::rich::wire_of(&rich_body(&writer));
        open(&writer, &point_file("🦊é"));
        view.poll_patches().unwrap();
        assert_eq!(writer.text("title"), "Plan");
        let before = rich_body(&writer);
        let late = view.edit(&old, &Value::text("Late title"));
        assert_eq!(writer.text("title"), "Plan", "{late:?}");
        assert!(!matches!(late, Ok(tilolang_runtime::EditOutcome::Applied)));
        assert!(title_input(&view).is_none());
        assert!(of_kind(view.tree(), "ui.Reactions").is_empty());
        assert!(texts(&view).iter().any(|s| s == "Plan"));
        let late = view.edit_rich(&editor, &gesture(&base, &["Late body"], false));
        assert!(!matches!(late, Ok(tilolang_runtime::EditOutcome::Applied)));
        assert_eq!(rich_body(&writer), before);
        writer.one(
            "new_document",
            vec![Value::resource(&writer.doc), Value::text("blank")],
        );
        view.poll_patches().unwrap();
        assert_eq!(of_kind(view.tree(), "ui.Reactions").len(), 1);
        view.edit(&title_input(&view).unwrap(), &Value::text("Independent"))
            .unwrap();
        assert_eq!(writer.text("title"), "Independent");
        assert!(writer.device.written_back("Plan.docx").is_none());
    }
    #[test]
    fn preview_direct() {
        let writer = Writer::new();
        open(&writer, &point_file("🦊é"));
        let view = writer.window();
        let key = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
        let before = rich_body(&writer);
        assert_eq!(
            opt_bool_prop(&view, "ui.BlockEditor", "read_only"),
            Some(true)
        );
        let edit = view.edit_rich(
            &key,
            &gesture(
                &tilolang_runtime::rich::wire_of(&before),
                &["Not a preview"],
                false,
            ),
        );
        assert_eq!(rich_body(&writer), before, "{edit:?}");
        assert!(matches!(edit, Ok(tilolang_runtime::EditOutcome::Denied)));
        assert!(matches!(
            view.edit(&key, &Writer::words("Other")),
            Ok(tilolang_runtime::EditOutcome::Denied)
        ));
        assert_eq!(rich_body(&writer), before);
        writer.one(
            "new_document",
            vec![Value::resource(&writer.doc), Value::text("blank")],
        );
        assert!(!flag(&writer, "view_only"));
        writer.one(
            "append_paragraph",
            vec![Value::resource(&writer.doc), Value::text("Independent")],
        );
        let next = writer.window();
        let editor = of_kind(next.tree(), "ui.BlockEditor")[0].key.clone();
        let base = tilolang_runtime::rich::wire_of(&rich_body(&writer));
        assert!(matches!(
            next.edit_rich(&editor, &gesture(&base, &["Independent edit"], false)),
            Ok(tilolang_runtime::EditOutcome::Applied)
        ));
        assert!(writer.body().contains("Independent edit"));
        writer
            .device
            .saving_to(Some("/run/tilo/chosen/records/Independent.docx"));
        let mut saved = writer.window();
        let save = menu_item(&saved, "File", "Save as Word (.docx)…");
        saved.fire(&save, "choose").unwrap();
        saved.poll_patches().unwrap();
        assert_eq!(
            writer.text("source"),
            "/run/tilo/chosen/records/Independent.docx"
        );
        let asks = writer.device.save_asks();
        assert_eq!(asks.len(), 1);
        let (name, offered) = asks.first().unwrap();
        assert_eq!(writer.device.saved(name).as_ref(), Some(offered));
        let first = tilo_doc_codecs::rich::blocks_of_document("docx", offered).unwrap();
        assert!(first.iter().any(|b| b.text == "Independent edit"));
        writer.one(
            "append_paragraph",
            vec![
                Value::resource(&writer.doc),
                Value::text("Second paragraph"),
            ],
        );
        writer.one("save", vec![Value::resource(&writer.doc)]);
        let bytes = writer.device.written_back("Independent.docx").unwrap();
        let copy = tilo_doc_codecs::rich::blocks_of_document("docx", &bytes).unwrap();
        assert!(copy.iter().any(|b| b.text == "Independent edit"));
        assert!(copy.iter().any(|b| b.text == "Second paragraph"));
        assert!(writer.device.written_back("Plan.docx").is_none());
    }
    #[test]
    fn preview_german() {
        let german = tilolang::messages::module_catalogue(include_str!(
            "../../../../apps/tl/word-processor/locales/de-DE.ftl"
        ));
        tilo_ui_base::i18n::I18nManager::install(
            "en-US",
            "de-DE",
            &[("en-US", ""), ("de-DE", german.as_str())],
        )
        .unwrap();
        let writer = Writer::new();
        writer.rt.set_words(stubs::ToolkitWords);
        open(&writer, &point_file("🦊é"));
        let shown = dump(writer.window().tree());
        assert!(shown.contains("Nur Textvorschau"), "{shown}");
        assert!(shown.contains("Kommentar"));
    }
    #[test]
    fn preview_compiler() {
        let writer = Writer::new();
        for (name, src) in [
            (
                "app",
                include_str!("../../../../apps/tl/word-processor/app.tl"),
            ),
            (
                "views",
                include_str!("../../../../apps/tl/word-processor/views.tl"),
            ),
        ] {
            let (f, _) = tilolang::parser::parse_file_at(src, 0, 0);
            let out = tilolang::print::print_file(f.header.as_ref(), &f.items, &f.comments);
            if src != out {
                let pos = src
                    .lines()
                    .zip(out.lines())
                    .position(|(a, b)| a != b)
                    .unwrap_or_default();
                panic!(
                    "{name} line {pos}: {:?}",
                    out.lines().skip(pos).take(10).collect::<Vec<_>>()
                );
            }
        }
        assert_eq!(
            writer.app.compiled.ids.to_text(),
            include_str!("../../../../apps/tl/word-processor/app.ids")
        );
    }
    #[test]
    fn preview_actions() {
        let file = point_file("🦊é");

        for (action, args) in [
            ("append_paragraph", vec![Value::text("New paragraph")]),
            ("replace_body", vec![Value::text("New body")]),
            (
                "replace_text",
                vec![
                    Value::text("plan"),
                    Value::text("schedule"),
                    Value::Bool(true),
                ],
            ),
            (
                "comment_on",
                vec![
                    Writer::words("Check Tuesday"),
                    Value::text("¶1"),
                    Value::Int(0),
                    Value::Int(1),
                ],
            ),
        ] {
            let writer = Writer::new();
            open(&writer, &file);
            assert!(flag(&writer, "view_only"));
            let before = rich_body(&writer);
            let mut input = vec![Value::resource(&writer.doc)];
            input.extend(args);
            assert!(
                writer.refused(action, input),
                "{action} accepted a preview edit"
            );
            assert_eq!(rich_body(&writer), before);
            assert!(writer.device.written_back("Plan.docx").is_none());
        }
    }
    fn point_file(prefix: &str) -> Vec<u8> {
        let mut package = tilo_doc_codecs::package::ZipPackage::read(&a_word_file()).unwrap();
        let comments =
            String::from_utf8(package.get("word/comments.xml").unwrap().to_vec()).unwrap();
        let extra = r#"<w:comment w:id="701" w:author="River"><w:p w14:paraId="ABCDEF01"><w:r><w:t>Check here</w:t></w:r></w:p></w:comment><w:comment w:id="702" w:author="Jules" w15:paraIdParent="ABCDEF01"><w:p w14:paraId="ABCDEF02"><w:r><w:t>Confirmed</w:t></w:r></w:p></w:comment>"#;
        package.set(
            "word/comments.xml",
            comments
                .replace("</w:comments>", &format!("{extra}</w:comments>"))
                .into_bytes(),
        );
        let xml = String::from_utf8(package.get("word/document.xml").unwrap().to_vec()).unwrap();
        let point = format!(
            r#"<w:p><w:r><w:t>{prefix}</w:t></w:r><w:r><w:commentReference w:id="701"/></w:r></w:p>"#
        );
        package.set(
            "word/document.xml",
            xml.replace("<w:body>", &format!("<w:body>{point}"))
                .into_bytes(),
        );
        package.write_opc().unwrap()
    }
    // Each conversion allocates local block ids. Verify both original
    // paragraphs independently before comparing across separate readers.
    fn preview_positions(writer: &Writer) -> Vec<serde_json::Value> {
        let mut notes: Vec<serde_json::Value> =
            serde_json::from_str(&writer.text("brought")).unwrap();
        assert_eq!(notes.len(), 2);
        let mut ids = std::collections::BTreeSet::new();
        for note in &mut notes {
            let fields = note.as_object_mut().unwrap();
            let id = fields.remove("block").unwrap();
            let block = id.as_str().unwrap();
            assert!(!block.is_empty() && ids.insert(block.to_owned()));
            let text = fields.get("text").unwrap().as_str().unwrap();
            match fields.get("author").unwrap().as_str().unwrap() {
                "River" => assert!(text.starts_with("¶1 · ")),
                "Ada Lovelace" => assert!(text.starts_with("¶2 · 4–8")),
                other => panic!("unexpected author {other}"),
            }
        }
        notes
    }
    #[test]
    fn point_recovery() {
        for prefix in ["", "🦊é"] {
            let file = point_file(prefix);
            let (doc, _) = tilo_doc_codecs::convert::import("docx", &file).unwrap();
            let snapshot = doc.as_ref().materialize();
            assert_eq!(snapshot.comments.len(), 2);
            let point = snapshot
                .comments
                .iter()
                .find(|c| c.author == "River")
                .unwrap();
            assert!(point.range.is_none());
            assert_eq!(point.replies.len(), 1);
            let writer = Writer::new();
            open(&writer, &file);
            assert!(
                writer.body().contains("The plan holds"),
                "{}",
                writer.text("notice")
            );
            assert!(writer.body().contains(prefix));
            assert!(
                rich_body(&writer)
                    .blocks
                    .iter()
                    .all(|b| b.marks.iter().all(|m| m.name != "comment"))
            );
            assert_eq!(panel(&writer).0, 0);
            let view = writer.window();
            let shown = dump(view.tree());
            for words in [
                "Check here",
                "Jules",
                "Confirmed",
                "Which Monday?",
                "Text preview only",
            ] {
                assert!(shown.contains(words), "{words} missing");
            }
            assert!(shown.contains(&format!("¶1 · {}", prefix.chars().count())));
            assert!(flag(&writer, "view_only"));
            assert_eq!(
                opt_bool_prop(&view, "ui.BlockEditor", "read_only"),
                Some(true)
            );
            assert!(writer.text("source").is_empty());
            assert!(!shown.contains("Save as Word"));
            let before = rich_body(&writer);
            let mut menu = writer.window();
            let letter = menu_item(&menu, "File", "Start from a letter");
            menu.fire(&letter, "choose").unwrap();
            menu.poll_patches().unwrap();
            let dialog = of_kind(menu.tree(), "ui.ModalDialog")
                .into_iter()
                .find(|node| {
                    node.props.get("title") == Some(&Value::text("Replace this document?"))
                })
                .unwrap()
                .key
                .clone();
            menu.fire(&dialog, "act_secondary").unwrap();
            menu.poll_patches().unwrap();
            assert_eq!(writer.text("title"), "Plan");
            assert!(texts(&menu).iter().any(|s| s == "Plan"));
            assert_eq!(rich_body(&writer), before);
            assert!(flag(&writer, "view_only"));
            assert!(writer.refused(
                "save_to",
                vec![Value::resource(&writer.doc), Value::text("Plan.docx")]
            ));
            assert!(writer.refused("save", vec![Value::resource(&writer.doc)]));
            assert!(writer.refused(
                "export_document",
                vec![Value::resource(&writer.doc), Value::text("docx")]
            ));
            assert_eq!(rich_body(&writer), before);
            let fresh = Writer::new();
            open(&fresh, &file);
            assert_eq!(fresh.body(), writer.body());
            assert_eq!(preview_positions(&fresh), preview_positions(&writer));
            assert!(writer.device.written_back("Plan.docx").is_none());
        }
    }
    fn open(w: &Writer, bytes: &[u8]) {
        w.one(
            "open_document",
            vec![
                Value::resource(&w.doc),
                Value::file(chosen(&w.device, "Plan.docx", DOCX, bytes, true)),
            ],
        );
    }
    fn panel(w: &Writer) -> (usize, usize, usize) {
        let view = w.window();
        let button = control(&view, "ui.ToolbarButton", "Comment");
        if !texts(&view).iter().any(|t| t == "Which Monday?") {
            view.press(&button).unwrap();
        }
        let view = w.window();
        (
            of_kind(view.tree(), "ui.Time").len(),
            texts(&view)
                .iter()
                .filter(|t| t.as_str() == "Review this")
                .count(),
            texts(&view)
                .iter()
                .filter(|t| t.as_str() == "Which Monday?")
                .count(),
        )
    }
    fn save(w: &Writer, ids: &[String], mode: &str) -> (Vec<u8>, usize) {
        w.one("save", vec![Value::resource(&w.doc)]);
        assert_eq!(w.text("notice"), "");
        let bytes = w.device.written_back("Plan.docx").unwrap();
        let mut zip =
            bounded_zip::BoundedArchive::from_bytes(&bytes, bounded_zip::ZipLimits::default())
                .unwrap();
        let comments = zip.read_text("word/comments.xml", 1_000_000).unwrap();
        let main = zip.read_text("word/document.xml", 1_000_000).unwrap();
        let expected = if mode == "single" { 1 } else { 3 };
        assert_eq!(
            comments.matches("Review this").count(),
            if mode == "single" { 1 } else { 2 }
        );
        assert_eq!(
            comments.matches("Which Monday?").count(),
            usize::from(mode != "single")
        );
        let parents: std::collections::BTreeSet<_> = comments
            .split("<w:comment ")
            .skip(1)
            .filter_map(|s| {
                let attrs = s.split('>').next()?;
                if attrs.contains("paraIdParent") {
                    return None;
                }
                attrs.split('"').nth(1)
            })
            .collect();
        assert_eq!(parents.len(), expected);
        for key in [
            "<w:commentRangeStart ",
            "<w:commentRangeEnd ",
            "<w:commentReference ",
        ] {
            let anchors = main
                .split(key)
                .skip(1)
                .filter_map(|s| s.split('"').nth(1))
                .collect::<Vec<_>>();
            assert_eq!(anchors.len(), expected);
            assert_eq!(
                anchors
                    .into_iter()
                    .collect::<std::collections::BTreeSet<_>>(),
                parents
            );
        }
        for (_, part) in zip.read_all().unwrap() {
            let text = String::from_utf8_lossy(&part);
            for id in ids {
                assert!(!text.contains(id));
            }
            assert!(!text.contains("tilo://") && !text.contains("/run/tilo/"));
        }

        let count = check_saved_threads(&bytes, mode);
        (bytes, count)
    }
    fn check_saved_threads(bytes: &[u8], mode: &str) -> usize {
        let blocks = tilo_doc_codecs::rich::blocks_of_document("docx", bytes).unwrap();
        let mut seen = vec![];
        for block in &blocks {
            for m in &block.marks {
                if m.name != "comment" {
                    continue;
                }
                let stamp =
                    tilo_doc_codecs::rich::comment_stamp(m.value.as_str().unwrap()).unwrap();
                let words = stamp
                    .blocks
                    .iter()
                    .map(|b| b.text.clone())
                    .collect::<Vec<_>>();
                if words == ["Review this"] {
                    let replies = stamp
                        .replies
                        .iter()
                        .flat_map(|r| r.blocks.iter().map(|b| b.text.clone()))
                        .collect::<Vec<_>>();
                    seen.push((m.start, m.end, stamp.author, stamp.date, replies));
                } else {
                    assert_eq!(words, ["Which Monday?"]);
                    assert_eq!(
                        (m.start, m.end, stamp.author.as_str()),
                        (4, 8, "Ada Lovelace")
                    );
                }
            }
        }
        seen.sort();
        let at = "2026-11-24T09:00:00Z";
        let mut want = vec![(0, 3, "Ada".to_owned(), at.to_owned(), Vec::<String>::new())];
        if mode != "single" {
            let (start, end) = match mode {
                "overlap" => (2, 5),
                "disjoint" => (9, 12),
                _ => (0, 3),
            };
            let author = if mode == "author" { "Ben" } else { "Ada" };
            let time = if mode == "time" {
                "2026-11-24T09:03:00Z"
            } else {
                at
            };
            let replies = if mode == "overlap" {
                vec!["Second answer".to_owned()]
            } else {
                vec![]
            };
            want.push((start, end, author.to_owned(), time.to_owned(), replies));
        }
        assert_eq!(seen, want, "{mode}");
        seen.len()
    }
    fn add_threads(w: &Writer, mode: &str) -> Vec<String> {
        open(w, &a_word_file());
        let mut ids = vec![];
        for i in 0..2 {
            if i == 1 && mode == "time" {
                w.rt.set_clock(|| "2026-11-24T09:03:00Z".to_owned());
            }
            let actor = if i == 1 && mode == "author" {
                ben()
            } else {
                me()
            };
            let (start, end) = match (mode, i) {
                ("overlap", 1) => (2, 5),
                ("disjoint", 1) => (9, 12),
                _ => (0, 3),
            };
            let id = w.app.action("comment_on");
            let InvokeOutcome::Done(Value::Ref(c)) =
                w.rt.invoke_action(
                    &actor,
                    (
                        id.as_str(),
                        vec![
                            Value::resource(&w.doc),
                            Writer::words("Review this"),
                            Value::text("¶1"),
                            Value::Int(start),
                            Value::Int(end),
                        ],
                    ),
                )
                .unwrap()
            else {
                panic!()
            };
            ids.push(c.target.id_string());
            if i == 0 {
                let edit = w.discussion.action("edit");
                assert!(
                    w.rt.invoke_action(
                        &ben(),
                        (
                            edit.as_str(),
                            vec![Value::Ref(c.clone()), Writer::words("Changed")]
                        )
                    )
                    .is_err()
                );
            } else if mode == "overlap" {
                w.discuss("reply", vec![Value::Ref(c), Writer::words("Second answer")]);
            }
        }
        assert_ne!(ids[0], ids[1]);
        ids
    }
    fn repeated_anchor_is_one_thread() {
        let mut doc = tilo_doc::Document::new();
        {
            let mut dm = doc.as_mut();
            let p = dm.insert_block(None, "paragraph");
            dm.splice_text(&p, 0, 0, "The plan holds.");
            let c = dm.insert_comment("Ada", "2026-11-24T09:00:00Z");
            let t = dm.insert_comment_block(&c, None, "paragraph").unwrap();
            dm.splice_comment_text(&c, &t, 0, 0, "Review this");
            for _ in 0..2 {
                dm.add_comment_mark(&p, 0, 3, &c);
            }
        }
        let single = Writer::new();
        open(
            &single,
            &tilo_doc_codecs::convert::export(&doc, &tilo_content::NoContent, "docx").unwrap(),
        );
        assert_eq!(panel(&single), (0, 1, 0));
        let (once, count) = save(&single, &[], "single");
        assert_eq!(count, 1);
        let mut repeated = tilo_doc_codecs::rich::blocks_of_document("docx", &once).unwrap();
        let block = repeated.first_mut().unwrap();
        let anchor = block
            .marks
            .iter()
            .find(|m| m.name == "comment")
            .unwrap()
            .clone();
        block.marks.push(anchor);
        let encoded = tilo_doc_codecs::rich::document_of_blocks(&repeated, "docx").unwrap();
        assert_eq!(check_saved_threads(&encoded, "single"), 1);
        let mut archive =
            bounded_zip::BoundedArchive::from_bytes(&encoded, bounded_zip::ZipLimits::default())
                .unwrap();
        assert_eq!(
            archive
                .read_text("word/document.xml", 1_000_000)
                .unwrap()
                .matches("<w:commentReference ")
                .count(),
            1
        );
    }
    #[test]
    fn distinct_comment_roundtrip() {
        repeated_anchor_is_one_thread();
        let mut results = vec![];
        for mode in ["author", "time", "identical", "overlap", "disjoint"] {
            let store = ResourceStore::in_memory();
            let w = Writer::with_store(store.clone());
            let ids = add_threads(&w, mode);
            let body = rich_body(&w);
            let marks = body
                .blocks
                .iter()
                .flat_map(|b| &b.marks)
                .filter(|m| m.name == "comment")
                .collect::<Vec<_>>();
            for id in &ids {
                assert!(marks.iter().any(|m| m.value.as_str() == Some(id.as_str())));
            }
            let local = (if mode == "overlap" { 3 } else { 2 }, 0, 1);
            assert_eq!(panel(&w), local);
            store.moved();
            let loaded = rich_body(&w);
            for id in &ids {
                assert!(
                    loaded
                        .blocks
                        .iter()
                        .flat_map(|b| &b.marks)
                        .any(|m| m.value.as_str() == Some(id.as_str()))
                );
            }
            w.device.refusing_writes(Some("File changed since opening"));
            w.one("save", vec![Value::resource(&w.doc)]);
            assert!(w.text("notice").contains("File changed"));
            assert!(w.device.written_back("Plan.docx").is_none());
            assert_eq!(rich_body(&w), loaded);
            w.device.refusing_writes(None);
            let (bytes, n) = save(&w, &ids, mode);
            open(&w, &bytes);
            assert_eq!(panel(&w), local);
            let fresh = Writer::new();
            open(&fresh, &bytes);
            assert_eq!(panel(&fresh), (0, 2, 1));
            fresh.one(
                "append_paragraph",
                vec![Value::resource(&fresh.doc), Value::text("A fresh edit.")],
            );
            let (edited, again) = save(&fresh, &ids, mode);
            assert!(
                tilo_doc_codecs::rich::blocks_of_document("docx", &edited)
                    .unwrap()
                    .iter()
                    .any(|b| b.text == "A fresh edit.")
            );
            results.push((mode, n, again));
        }
        assert_eq!(
            results,
            vec![
                ("author", 2, 2),
                ("time", 2, 2),
                ("identical", 2, 2),
                ("overlap", 2, 2),
                ("disjoint", 2, 2)
            ]
        );
    }

    // A read fails once after eviction. A second read made while preparing
    // a write would succeed, but it cannot validate an already computed edit.
    fn unavailable_body(observe: bool) {
        use collab_types::store::wire::{Command, Reply};
        use std::{cell::Cell, rc::Rc};
        use tilo_resource_store::{LocalPort, Port};
        use tilolang_runtime::rich::wire_of;

        struct Interrupt {
            port: LocalPort,
            observe: bool,
            fail_title: Cell<bool>,
            fail: Cell<bool>,
            writes: Cell<usize>,
        }

        impl Port for Interrupt {
            fn observe_rich(&self) -> bool {
                self.observe
            }

            fn command(&self, command: Command) -> Result<Reply, String> {
                if matches!(command, Command::Get { .. }) && self.fail_title.replace(false) {
                    return Err("interrupted title read".into());
                }
                if matches!(
                    command,
                    Command::Content { .. } | Command::ObserveRich { .. }
                ) && self.fail.replace(false)
                {
                    return Err("interrupted document read".into());
                }
                if command.writes() {
                    self.writes.set(self.writes.get().saturating_add(1));
                }
                self.port.command(command)
            }
        }

        let port = Rc::new(Interrupt {
            port: LocalPort::in_memory(),
            observe,
            fail_title: Cell::new(false),
            fail: Cell::new(false),
            writes: Cell::new(0),
        });
        let store = ResourceStore::new(port.clone());
        let writer = Writer::with_store(store.clone());
        let mut view = writer.window();
        let key = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
        let title = title_input(&view).unwrap();
        view.edit(&title, &Value::text("Orchard plan")).unwrap();
        view.poll_patches().unwrap();
        store.moved();
        let offered = port.writes.get();
        let history = writer.rt.history(&writer.doc.doc).unwrap().len();
        port.fail_title.set(true);
        let result = view.edit(&title, &Value::text("Pear plan"));
        assert!(!port.fail_title.get());
        store.moved();
        assert_eq!(writer.text("title"), "Orchard plan", "{result:?}");
        assert_eq!(writer.rt.history(&writer.doc.doc).unwrap().len(), history);
        assert_eq!(port.writes.get(), offered);
        assert!(matches!(
            result,
            Err(tilolang_runtime::RuntimeError::Store(_))
        ));
        view.poll_patches().unwrap();
        view.edit(&title, &Value::text("Pear plan")).unwrap();
        view.poll_patches().unwrap();
        assert_eq!(writer.text("title"), "Pear plan");
        let empty = wire_of(&rich_body(&writer));
        assert!(empty.blocks.is_empty());
        view.edit_rich(&key, &gesture(&empty, &["Orchard"], false))
            .unwrap();
        view.poll_patches().unwrap();
        let held = rich_body(&writer);
        assert_eq!(wire_of(&held), wire_paragraphs(&["Orchard"]));
        let before = writer.rt.history(&writer.doc.doc).unwrap().len();
        let offered = port.writes.get();
        store.moved();
        port.fail.set(true);
        let incoming = gesture(&empty, &["Pear"], false);
        let result = view.edit_rich(&key, &incoming);
        assert!(!port.fail.get());
        store.moved();
        assert_eq!(rich_body(&writer), held);
        assert_eq!(port.writes.get(), offered);
        assert_eq!(writer.rt.history(&writer.doc.doc).unwrap().len(), before);
        assert!(matches!(
            result,
            Err(tilolang_runtime::RuntimeError::Store(_))
        ));
        view.poll_patches().unwrap();
        let Some(Value::Rich(bound)) = view.bound_value(&key) else {
            panic!("no bound editor")
        };
        assert_eq!(bound, held);

        // The last undoable edit is still Orchard. Deliberately submit the
        // retained input again only after observing the cleared document.
        assert!(store.undo_last(Some(&me())).unwrap());
        view.poll_patches().unwrap();
        assert_eq!(wire_of(&rich_body(&writer)), incoming.base);
        view.edit_rich(&key, &incoming).unwrap();
        view.poll_patches().unwrap();
        store.moved();
        assert_eq!(wire_of(&rich_body(&writer)), incoming.now);
    }

    #[test]
    fn unavailable_rich_local_body() {
        unavailable_body(false);
    }

    #[test]
    fn unavailable_rich_observed_body() {
        unavailable_body(true);
    }

    /// Every recorded change the document holds, by the kind that recorded it (inserted or
    /// deleted words), what it reads and the stamp of who made it.
    fn recorded(writer: &Writer) -> Vec<(String, String, tilo_doc_codecs::rich::ChangeStamp)> {
        rich_body(writer)
            .blocks
            .iter()
            .flat_map(|block| {
                block.marks.iter().map(move |mark| {
                    let words = block
                        .text
                        .chars()
                        .skip(mark.start)
                        .take(mark.end.saturating_sub(mark.start))
                        .collect::<String>();
                    (
                        mark.name.clone(),
                        words,
                        mark.value
                            .as_str()
                            .and_then(tilo_doc_codecs::rich::change_stamp),
                    )
                })
            })
            .filter_map(|(kind, words, stamp)| {
                (kind == "ins" || kind == "del")
                    .then(|| (kind, words, stamp.expect("a stamped change")))
            })
            .collect()
    }

    /// The key of the one `kind` node in `view` whose `label` reads `label`.
    fn control(view: &tilolang_runtime::ViewInstance, kind: &str, label: &str) -> String {
        let found: Vec<String> = of_kind(view.tree(), kind)
            .into_iter()
            .filter(|node| node.props.get("label") == Some(&Value::text(label)))
            .map(|node| node.key.clone())
            .collect();
        assert_eq!(
            found.len(),
            1,
            "one {kind} reads {label:?}:\n{}",
            dump(view.tree())
        );
        found[0].clone()
    }

    /// What the editor in `view` was asked for: the formatting command carried by its `format`.
    fn asked_of(view: &tilolang_runtime::ViewInstance) -> String {
        let editor = of_kind(view.tree(), "ui.BlockEditor")[0];
        match editor.props.get("format") {
            Some(Value::Text(ask)) => ask.clone(),
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Text(ask) => ask.clone(),
                other => panic!("the editor's format reads {other:?}"),
            },
            other => panic!("the editor's format reads {other:?}"),
        }
    }

    /// How much larger the editor in `view` shows the page.
    fn shown_zoom(view: &tilolang_runtime::ViewInstance) -> f64 {
        let editor = of_kind(view.tree(), "ui.BlockEditor")[0];
        match editor.props.get("zoom") {
            Some(Value::Float(zoom)) => *zoom,
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Float(zoom) => *zoom,
                other => panic!("the editor's zoom reads {other:?}"),
            },
            other => panic!("the editor's zoom reads {other:?}"),
        }
    }

    /// Every text the window shows.
    fn texts(view: &tilolang_runtime::ViewInstance) -> Vec<String> {
        of_kind(view.tree(), "ui.Text")
            .into_iter()
            .filter_map(|text| text.props.get("value").and_then(Value::as_text))
            .map(str::to_owned)
            .collect()
    }

    fn file_of(outcome: InvokeOutcome) -> FileValue {
        match outcome {
            InvokeOutcome::Done(Value::File(file)) => (*file).clone(),
            other => panic!("a file was expected, got {other:?}"),
        }
    }

    /// The document's body as the field holds it.
    fn rich_body(writer: &Writer) -> RichValue {
        match writer.rt.read(&writer.doc, "body").unwrap() {
            Value::Rich(body) => body,
            other => panic!("body reads {other:?}"),
        }
    }

    fn some(value: Value) -> Value {
        Value::Opt(Some(Box::new(value)))
    }

    tilo_test_env::scenario! {
        fn e2e_word_processor_1;

        phase a_document_starts_from_a_template_and_keeps_its_title_empty;
        {
            let writer = Writer::new();
            writer.one(
                "new_document",
                vec![Value::resource(&writer.doc), Value::text("letter")],
            );
            assert_eq!(writer.text("title"), "", "the first words name it");
            assert_eq!(writer.text("started"), "letter");
            let body = writer.body();
            assert!(body.contains("Dear [Recipient Name]"), "{body}");
            assert!(body.lines().any(|line| line == "[Street Address]"), "{body}");

            let report = Writer::new();
            report.one(
                "new_document",
                vec![Value::resource(&report.doc), Value::text("report")],
            );
            let fields = report.body();
            for label in ["Author:", "Date:", "Status:"] {
                assert!(fields.lines().any(|line| line.starts_with(label)), "{fields}");
            }
        }

        phase tables_grow_and_shrink_with_their_actions;
        {
            let writer = Writer::new();
            writer.one(
                "insert_table",
                vec![Value::resource(&writer.doc), Value::Int(2), Value::Int(2)],
            );
            let body = writer.markdown();
            assert!(body.contains("| Column | Column |"), "{body}");
            assert_eq!(body.lines().filter(|l| l.starts_with('|')).count(), 4);
            assert_eq!(
                writer.body().lines().filter(|l| l.starts_with('|')).count(),
                4
            );

            writer.one("add_row", vec![Value::resource(&writer.doc)]);
            assert_eq!(
                writer.body().lines().filter(|l| l.starts_with('|')).count(),
                5
            );
            writer.one(
                "delete_row",
                vec![Value::resource(&writer.doc), Value::Int(2)],
            );
            assert_eq!(
                writer.body().lines().filter(|l| l.starts_with('|')).count(),
                4,
                "the row added is gone again"
            );
        }

        phase the_page_header_and_footer_are_the_documents_own;
        {
            let writer = Writer::new();
            writer.one(
                "set_page_words",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("header"),
                    Value::text("Q3 report"),
                ],
            );
            writer.one(
                "set_page_words",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("footer"),
                    Value::text("Internal"),
                ],
            );
            assert_eq!(writer.text("header"), "Q3 report");
            assert_eq!(writer.text("footer"), "Internal");

            assert!(
                writer.refused(
                    "set_page_words",
                    vec![
                        Value::resource(&writer.doc),
                        Value::text("margin"),
                        Value::text("nowhere"),
                    ],
                ),
                "a page has a header and a footer, not a margin"
            );
        }

        phase a_table_of_contents_is_a_field_the_headings_fill;
        {
            let writer = Writer::new();
            writer.one(
                "replace_body",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("# One\n\nSaid.\n\n## Two\n\nMore."),
                ],
            );
            writer.one("generate_toc", vec![Value::resource(&writer.doc)]);
            assert!(
                writer.markdown().starts_with("[TOC]"),
                "{}",
                writer.markdown()
            );
            assert!(
                writer.refused("generate_toc", vec![Value::resource(&writer.doc)]),
                "a document lists its headings once"
            );
        }

        phase a_file_opens_into_the_document_and_writes_out_again;
        {
            let writer = Writer::new();
            let file = writer
                .device
                .keeping("notes.txt", "text/plain", b"First line.\n\nSecond line.");
            writer.one(
                "open_document",
                vec![Value::resource(&writer.doc), Value::file(file)],
            );
            assert_eq!(writer.text("title"), "notes");
            assert_eq!(writer.markdown().trim(), "First line.\n\nSecond line.");

            let exported = file_of(writer.call("export_text", vec![Value::resource(&writer.doc)]));
            assert_eq!(exported.name, "notes.txt");
            let markdown = file_of(writer.call("export_content", vec![Value::resource(&writer.doc)]));
            assert_eq!(markdown.name, "notes.md");
        }

        phase the_page_zooms_from_the_toolbar_and_the_band_says_how_large_it_reads;
        {
            let writer = Writer::new();
            let mut view = writer.window();
            assert!(
                (shown_zoom(&view) - 1.0).abs() < f64::EPSILON,
                "a page opens at its own size"
            );

            let larger = control(&view, "ui.ToolbarButton", "Zoom in");
            view.press(&larger).unwrap();
            view.poll_patches().unwrap();
            assert!((shown_zoom(&view) - 1.25).abs() < f64::EPSILON);
            assert!(
                texts(&view).iter().any(|text| text == "125%"),
                "the band names the size the page reads at: {:?}",
                texts(&view)
            );

            let smaller = control(&view, "ui.ToolbarButton", "Zoom out");
            view.press(&smaller).unwrap();
            view.press(&smaller).unwrap();
            view.poll_patches().unwrap();
            assert!(
                (shown_zoom(&view) - 0.8).abs() < f64::EPSILON,
                "two steps back from 125%"
            );

            // The page's menu names the sizes it is set at, and choosing one sets it.
            let menu = view.tree().clone();
            let half = of_kind(&menu, "ui.MenuItem")
                .into_iter()
                .find(|item| item.props.get("label") == Some(&Value::text("150%")))
                .unwrap_or_else(|| panic!("the menu names each size:\n{}", dump(&menu)));
            let half = half.key.clone();
            view.fire(&half, "choose").unwrap();
            view.poll_patches().unwrap();
            assert!((shown_zoom(&view) - 1.5).abs() < f64::EPSILON);
        }

        phase the_band_counts_the_sheets_the_page_fills;
        {
            let writer = Writer::new();
            let mut view = writer.window();
            assert!(
                !texts(&view).iter().any(|text| text.ends_with(" pages")),
                "one sheet says nothing: {:?}",
                texts(&view)
            );
            let editor = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
            view.fire_with(&editor, "page_count", Some(&Value::Int(3)))
                .unwrap();
            view.poll_patches().unwrap();
            assert!(
                texts(&view).iter().any(|text| text == "3 pages"),
                "the band counts what the editor reports: {:?}",
                texts(&view)
            );
            // The sheet the caret is on joins the count, and follows the caret.
            view.fire_with(&editor, "page_shown", Some(&Value::Int(2)))
                .unwrap();
            view.poll_patches().unwrap();
            assert!(
                texts(&view).iter().any(|text| text == "Page 2 of 3"),
                "the band says which sheet of how many: {:?}",
                texts(&view)
            );
            view.fire_with(&editor, "page_shown", Some(&Value::Int(3)))
                .unwrap();
            view.poll_patches().unwrap();
            assert!(
                texts(&view).iter().any(|text| text == "Page 3 of 3"),
                "{:?}",
                texts(&view)
            );
        }
    }

    tilo_test_env::scenario! {
        fn e2e_word_processor_2;

        phase the_panels_ask_the_editor_for_spacing_and_a_pictures_shape;
        {
            let writer = Writer::new();
            let mut view = writer.window();

            // The paragraph panel's line spacing, as the paragraph's own command.
            let styles = control(&view, "ui.ToolbarButton", "Styles");
            view.press(&styles).unwrap();
            view.poll_patches().unwrap();
            let spaced = control(&view, "ui.Chip", "1.5");
            view.press(&spaced).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(asked_of(&view), "spacing:1.5:1");

            // The Text panel's picture inspector: each control names the picture change it makes.
            let text = control(&view, "ui.ToolbarButton", "Text");
            view.press(&text).unwrap();
            view.poll_patches().unwrap();
            let larger = control(&view, "ui.Chip", "Larger");
            view.press(&larger).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(asked_of(&view), "picture:size:up:2");
            let wrapped = control(&view, "ui.Chip", "Left");
            view.press(&wrapped).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(asked_of(&view), "picture:wrap:left:3");
        }

        phase a_comment_is_the_discussions_and_anchored_to_the_words_it_is_about;
        {
            let writer = Writer::new();
            writer.one(
                "open_document",
                vec![
                    Value::resource(&writer.doc),
                    Value::file(writer.device.keeping(
                        "plan.md",
                        "text/markdown",
                        b"# Plan\n\nWe open on Monday.\n",
                    )),
                ],
            );
            let InvokeOutcome::Done(Value::Ref(comment)) = writer.call(
                "comment_on",
                vec![
                    Value::resource(&writer.doc),
                    Writer::words("Which Monday?"),
                    Value::text("\u{b6}2"),
                    Value::Int(0),
                    Value::Int(2),
                ],
            ) else {
                panic!("the comment is the answer");
            };
            match writer.rt.read(&comment.target, "text").unwrap() {
                Value::Rich(text) => assert_eq!(text.written_text(), "Which Monday?"),
                other => panic!("the comment's text reads {other:?}"),
            }
            let Value::Rich(body) = writer.rt.read(&writer.doc, "body").unwrap() else {
                panic!("the body is rich text");
            };
            assert!(
                format!("{body:?}").contains(&comment.target.id_string()),
                "the words carry the comment's mark: {body:?}"
            );
            let InvokeOutcome::Done(Value::Ref(plain)) = writer.call(
                "comment_on",
                vec![Value::resource(&writer.doc), Writer::words("Looks good.")],
            ) else {
                panic!("a comment on the whole document is the answer too");
            };
            assert_ne!(plain.target, comment.target);
        }

        phase the_window_search_replaces_what_it_found;
        {
            let writer = Writer::new();
            writer.one(
                "replace_body",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("Monday stands. Monday goes.\n\nMonday stays."),
                ],
            );
            let mut view = writer.window();
            let shell = of_kind(view.tree(), "ui.NavShell")[0].key.clone();
            view.fire_with(&shell, "search", Some(&Value::text("Monday")))
                .unwrap();
            view.poll_patches().unwrap();

            let replacement = of_kind(view.tree(), "ui.TextInput")
                .into_iter()
                .find(|field| field.props.get("placeholder") == Some(&Value::text("The replacement")))
                .unwrap_or_else(|| {
                    panic!(
                        "the search line takes a replacement:\n{}",
                        dump(view.tree())
                    )
                })
                .key
                .clone();
            view.edit(&replacement, &Value::text("Tuesday")).unwrap();
            view.poll_patches().unwrap();
            let all = control(&view, "ui.Button", "Replace all");
            view.press(&all).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                writer.markdown().trim(),
                "Tuesday stands. Tuesday goes.\n\nTuesday stays.",
                "every passage the search found is written over"
            );
            assert!(
                of_kind(view.tree(), "ui.Button")
                    .iter()
                    .any(|button| button.props.get("label") == Some(&Value::text("Replace"))),
                "the line writes one over too"
            );
        }

        phase a_column_added_then_a_row_keeps_the_table;
        {
            let writer = Writer::new();
            writer.one(
                "insert_table",
                vec![Value::resource(&writer.doc), Value::Int(2), Value::Int(2)],
            );
            writer.one("add_column", vec![Value::resource(&writer.doc)]);
            writer.one("add_row", vec![Value::resource(&writer.doc)]);
            let body = writer.markdown();
            assert_eq!(
                body.lines().filter(|l| l.starts_with('|')).count(),
                5,
                "the table still stands, its head, its rule and the rows: {body}"
            );
            assert_eq!(
                body.lines()
                    .filter(|l| l.starts_with('|'))
                    .map(|l| l.matches('|').count())
                    .collect::<Vec<_>>(),
                [4, 4, 4, 4, 4],
                "every row holds the column added: {body}"
            );
        }

        phase a_cell_is_written_and_a_replace_keeps_the_comments_around_it;
        {
            let writer = Writer::new();
            writer.one(
                "open_document",
                vec![
                    Value::resource(&writer.doc),
                    Value::file(writer.device.keeping(
                        "plan.md",
                        "text/markdown",
                        b"# Plan\n\nWe open on Monday at nine.\n",
                    )),
                ],
            );
            let InvokeOutcome::Done(Value::Ref(comment)) = writer.call(
                "comment_on",
                vec![
                    Value::resource(&writer.doc),
                    Writer::words("Which Monday?"),
                    Value::text("\u{b6}2"),
                    Value::Int(11),
                    Value::Int(17),
                ],
            ) else {
                panic!("the comment is the answer");
            };
            writer.one(
                "insert_table",
                vec![Value::resource(&writer.doc), Value::Int(1), Value::Int(2)],
            );
            // One cell is written: its words change, the rest of the table and the words above
            // stay as they were, the comment's mark with them.
            writer.one(
                "write_cell",
                vec![
                    Value::resource(&writer.doc),
                    Value::Int(2),
                    Value::Int(2),
                    Value::text("Ada | Lovelace"),
                ],
            );
            let body = writer.markdown();
            assert!(
                body.contains("| Column | Column |") && body.contains(" Ada \\| Lovelace |"),
                "the cell holds the words, its bar escaped: {body}"
            );
            assert!(
                format!("{:?}", rich_body(&writer)).contains(&comment.target.id_string()),
                "writing a cell leaves the comment where it was"
            );

            // Replacing every "Monday" keeps the comment over what replaced it.
            writer.one(
                "replace_text",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("Monday"),
                    Value::text("Tuesday"),
                    Value::Bool(true),
                ],
            );
            let rich = rich_body(&writer);
            let said = rich
                .blocks
                .iter()
                .find(|block| block.text.contains("Tuesday"))
                .unwrap_or_else(|| panic!("the words were replaced: {rich:?}"));
            let mark = said
                .marks
                .iter()
                .find(|mark| mark.name == "comment")
                .unwrap_or_else(|| panic!("the comment's mark stays: {said:?}"));
            let marked: String = said
                .text
                .chars()
                .skip(mark.start)
                .take(mark.end - mark.start)
                .collect();
            assert_eq!(
                marked, "Tuesday",
                "the mark covers the words that replaced its own"
            );
            assert!(rich.blocks.iter().any(|block| block.text.contains("Ada")));

            // Rows and columns come and go by place; the last one never does.
            writer.one(
                "add_column",
                vec![Value::resource(&writer.doc), Value::Int(1)],
            );
            assert!(
                writer.markdown().contains("| Column |  | Column |"),
                "{}",
                writer.markdown()
            );
            writer.one(
                "delete_column",
                vec![Value::resource(&writer.doc), Value::Int(2)],
            );
            writer.one("delete_table", vec![Value::resource(&writer.doc)]);
            assert!(!writer.markdown().contains('|'), "{}", writer.markdown());
            assert!(writer.markdown().contains("Tuesday at nine"));
        }

        phase named_styles_are_the_documents_and_changed_made_copied_and_deleted;
        {
            let writer = Writer::new();
            let doc = || Value::resource(&writer.doc);
            writer.one("append_paragraph", vec![doc(), Value::text("A line.")]);
            writer.one(
                "set_style_look",
                vec![
                    doc(),
                    Value::text("Quote"),
                    some(Value::text("serif")),
                    some(Value::Float(14.0)),
                    some(Value::Bool(true)),
                ],
            );
            let looks = rich_body(&writer).styles.expect("the table is kept");
            let quote = looks.get("Quote").expect("the quote's look");
            assert_eq!(
                quote.get("font"),
                Some(&tilo_doc::AttrVal::Str("serif".into()))
            );
            assert_eq!(quote.get("size"), Some(&tilo_doc::AttrVal::Float(14.0)));
            assert_eq!(quote.get("bold"), Some(&tilo_doc::AttrVal::Bool(true)));
            assert_eq!(writer.body().trim(), "A line.", "the words are not touched");

            writer.one(
                "new_style",
                vec![doc(), Value::text("Aside"), Value::text("Quote")],
            );
            writer.one("duplicate_style", vec![doc(), Value::text("Aside")]);
            let looks = rich_body(&writer).styles.expect("the table is kept");
            assert_eq!(
                looks.get("Aside"),
                looks.get("Quote"),
                "a new style starts as its source"
            );
            assert_eq!(looks.get("Aside copy"), looks.get("Aside"));
            assert!(writer.refused("new_style", vec![doc(), Value::text("Aside")]));

            writer.one("delete_style", vec![doc(), Value::text("Aside copy")]);
            let looks = rich_body(&writer).styles.expect("the table is kept");
            assert!(!looks.contains_key("Aside copy"));
            assert!(
                writer.refused("delete_style", vec![doc(), Value::text("Heading 1")]),
                "a style every document has stays"
            );
            assert!(writer.refused(
                "set_style_look",
                vec![doc(), Value::text("Nowhere"), some(Value::text("serif"))],
            ));

            // The panel sets the style the person chose.
            let mut view = writer.window();
            let styles = control(&view, "ui.ToolbarButton", "Styles");
            view.press(&styles).unwrap();
            view.poll_patches().unwrap();
            let aside = control(&view, "ui.Chip", "Aside");
            view.press(&aside).unwrap();
            view.poll_patches().unwrap();
            let mono = control(&view, "ui.Chip", "Mono");
            view.press(&mono).unwrap();
            view.poll_patches().unwrap();
            let looks = rich_body(&writer).styles.expect("the table is kept");
            assert_eq!(
                looks.get("Aside").and_then(|look| look.get("font")),
                Some(&tilo_doc::AttrVal::Str("mono".into()))
            );
            assert_eq!(
                asked_of(&view),
                "style:Aside:1",
                "choosing a style sets the paragraph the caret is in in it"
            );
        }

        phase the_windows_toolbar_and_outline_are_there;
        {
            let writer = Writer::new();
            let window = writer
                .rt
                .open_view(
                    &me(),
                    &writer.app.view("writer"),
                    vec![Value::resource(&writer.doc)],
                )
                .unwrap();
            let shown = crate::common::dump(window.tree());
            for expected in ["Bold", "Table of contents", "Outline", "File"] {
                assert!(shown.contains(expected), "no {expected} in\n{shown}");
            }
        }
    }

    /// A Word file as one a colleague sends: two paragraphs, a comment over the first and a
    /// tracked insertion and deletion in the second.
    fn a_word_file() -> Vec<u8> {
        let mut document = tilo_doc::Document::new();
        {
            let mut dm = document.as_mut();
            let first = dm.insert_block(None, "paragraph");
            dm.splice_text(&first, 0, 0, "The plan holds. We ship on Monday.");
            let comment = dm.insert_comment("Ada Lovelace", "2026-03-02T10:00:00Z");
            if let Some(words) = dm.insert_comment_block(&comment, None, "paragraph") {
                dm.splice_comment_text(&comment, &words, 0, 0, "Which Monday?");
            }
            dm.add_comment_mark(&first, 4, 8, &comment);
            let second = dm.insert_block(Some(&first), "paragraph");
            dm.splice_text(&second, 0, 0, "We ship on Tuesday.");
            let inserted = dm.insert_change(
                tilo_doc::snapshot::ChangeKind::Ins,
                "Grace Hopper",
                "2026-03-02T11:00:00Z",
            );
            dm.add_change_mark(
                tilo_doc::snapshot::ChangeKind::Ins,
                &second,
                3,
                7,
                &inserted,
            );
            let deleted = dm.insert_change(
                tilo_doc::snapshot::ChangeKind::Del,
                "Grace Hopper",
                "2026-03-02T11:00:00Z",
            );
            dm.add_change_mark(
                tilo_doc::snapshot::ChangeKind::Del,
                &second,
                11,
                18,
                &deleted,
            );
        }
        tilo_doc_codecs::convert::export(&document, &tilo_content::NoContent, "docx")
            .expect("a Word file")
    }

    /// A one-pixel picture, as a file carries one.
    const TINY_PNG: [u8; 69] = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xf7, 0x03, 0x41, 0x43, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    /// A Word file as one a colleague sends with everything the page never shows: its header and
    /// footer, a footnote, a bookmark, two columns and a picture, beside one paragraph.
    fn a_word_file_with_parts() -> Vec<u8> {
        let mut document = tilo_doc::Document::new();
        let mut inputs = tilo_content::ContentInputs::new();
        let first = document.insert_block(None, "paragraph");
        document.splice_text(&first, 0, 0, "The plan holds. We ship on Monday.");
        document.add_bookmark(&first, 4, 8, "plan");
        let header = document.insert_header_block(None, "paragraph");
        document.splice_header_text(&header, 0, 0, "Quarterly report");
        let footer = document.insert_footer_block(None, "paragraph");
        document.splice_footer_text(&footer, 0, 0, "Confidential");
        let note = document.insert_footnote(&first, 14);
        if let Some(words) = document.insert_note_block(&note, None, "paragraph") {
            document.splice_note_text(&note, &words, 0, 0, "Monday is the planned day.");
        }
        document.as_mut().set_columns(2, None);
        let hash = document.attach(&TINY_PNG, &mut inputs);
        let picture = document.insert_block(Some(&first), "image");
        {
            let mut dm = document.as_mut();
            dm.set_attr(&picture, "blob", hash.as_str());
            dm.set_attr(&picture, "width", 16_i64);
            dm.set_attr(&picture, "height", 16_i64);
        }
        tilo_doc_codecs::convert::export(&document, &inputs, "docx").expect("a Word file")
    }

    const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

    /// A file the chooser answered as the person chose it: where it stands, and whether the host
    /// opened it for writing.
    fn chosen(device: &Files, name: &str, media: &str, bytes: &[u8], editable: bool) -> FileValue {
        device
            .keeping(name, media, bytes)
            .with_path(format!("/run/tilo/chosen/records/{name}"))
            .with_editable(editable)
    }

    /// The key of the one `ui.MenuItem` reading `label` in the menu of the `ui.MenuButton`
    /// reading `menu`: the items the runtime sends under the button, or after it among its
    /// parent's children.
    fn menu_item(view: &tilolang_runtime::ViewInstance, menu: &str, label: &str) -> String {
        fn walk(
            node: &tilolang_runtime::UiNode,
            menu: &str,
            label: &str,
            found: &mut std::collections::BTreeSet<String>,
        ) {
            let is_menu = |child: &tilolang_runtime::UiNode| {
                child.kind == "ui.MenuButton"
                    && child.props.get("label") == Some(&Value::text(menu))
            };
            let is_item = |child: &tilolang_runtime::UiNode| {
                child.kind == "ui.MenuItem" && child.props.get("label") == Some(&Value::text(label))
            };
            if node.children.iter().any(is_menu) {
                for child in &node.children {
                    if is_item(child) {
                        found.insert(child.key.clone());
                    }
                }
                let mut after = false;
                for child in &node.children {
                    if is_menu(child) {
                        after = true;
                    } else if after && child.kind == "ui.MenuItem" {
                        if is_item(child) {
                            found.insert(child.key.clone());
                        }
                    } else if after {
                        after = false;
                    }
                }
            }
            for child in &node.children {
                walk(child, menu, label, found);
            }
        }
        // A label the tree holds once is that item, wherever the runtime lays it: the window's
        // own item menu can name an action the view's menu names too, and then the menu the
        // button opens decides.
        let everywhere: std::collections::BTreeSet<String> = of_kind(view.tree(), "ui.MenuItem")
            .into_iter()
            .filter(|node| node.props.get("label") == Some(&Value::text(label)))
            .map(|node| node.key.clone())
            .collect();
        if everywhere.len() == 1 {
            return everywhere.into_iter().next().unwrap_or_default();
        }
        let mut found = std::collections::BTreeSet::new();
        walk(view.tree(), menu, label, &mut found);
        assert_eq!(
            found.len(),
            1,
            "one {label:?} in the {menu} menu, found {found:?}:\n{}",
            dump(view.tree())
        );
        found.into_iter().next().unwrap_or_default()
    }

    fn flag(writer: &Writer, field: &str) -> bool {
        match writer.rt.read(&writer.doc, field).unwrap() {
            Value::Bool(flag) => flag,
            other => panic!("{field} reads {other:?}"),
        }
    }

    /// An option-valued prop of the one `kind` node in `view` whose `label` reads `label`.
    fn opt_bool_prop(
        view: &tilolang_runtime::ViewInstance,
        kind: &str,
        prop: &str,
    ) -> Option<bool> {
        let node = of_kind(view.tree(), kind)[0].clone();
        match node.props.get(prop) {
            Some(Value::Bool(flag)) => Some(*flag),
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Bool(flag) => Some(*flag),
                other => panic!("{prop} reads {other:?}"),
            },
            Some(Value::Opt(None)) | None => None,
            other => panic!("{prop} reads {other:?}"),
        }
    }

    fn opt_text_prop(
        view: &tilolang_runtime::ViewInstance,
        kind: &str,
        prop: &str,
    ) -> Option<String> {
        let node = of_kind(view.tree(), kind)[0].clone();
        match node.props.get(prop) {
            Some(Value::Text(text)) => Some(text.clone()),
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Text(text) => Some(text.clone()),
                other => panic!("{prop} reads {other:?}"),
            },
            Some(Value::Opt(None)) | None => None,
            other => panic!("{prop} reads {other:?}"),
        }
    }

    tilo_test_env::scenario! {
        fn e2e_word_processor_3;

        phase a_word_file_opens_its_comments_and_changes_and_saves_back_where_it_was_read;
        {
            let writer = Writer::new();
            let file = chosen(
                &writer.device,
                "Note.docx",
                DOCX,
                &a_word_file(),
                true,
            );
            writer.one(
                "open_document",
                vec![Value::resource(&writer.doc), Value::file(file)],
            );
            assert_eq!(writer.text("title"), "Note");
            assert_eq!(writer.text("source_name"), "Note.docx");
            assert_eq!(writer.text("format"), "docx");
            assert_eq!(
                writer.text("source"),
                "/run/tilo/chosen/records/Note.docx",
                "the page saves back where it was read"
            );
            assert!(!flag(&writer, "view_only"));
            assert!(
                writer.body().contains("We ship on Tuesday."),
                "{}",
                writer.body()
            );
            assert!(
                writer.text("brought").contains("Ada Lovelace")
                    && writer.text("brought").contains("Which Monday?"),
                "the page lists the comments the file brought: {}",
                writer.text("brought")
            );
            let body = format!("{:?}", rich_body(&writer));
            assert!(
                body.contains("Ada Lovelace") && body.contains("Grace Hopper"),
                "the comments and changes ride in the marks: {body}"
            );

            // A person writes, and Ctrl+S writes the file back: still a Word file, with its
            // comment and both tracked changes.
            writer.one(
                "append_paragraph",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("A line written in Tilo."),
                ],
            );
            writer.one("save", vec![Value::resource(&writer.doc)]);
            assert_eq!(writer.text("notice"), "", "a save that worked says nothing");
            let saved = writer
                .device
                .written_back("Note.docx")
                .expect("the file was written back where it was read");
            let blocks = tilo_doc_codecs::rich::blocks_of_document("docx", &saved)
                .expect("the saved file is a Word file");
            let comments: Vec<String> = blocks
                .iter()
                .flat_map(|block| block.marks.iter())
                .filter(|mark| mark.name == tilo_doc::schema::MARK_COMMENT)
                .filter_map(|mark| mark.value.as_str())
                .filter_map(tilo_doc_codecs::rich::comment_stamp)
                .map(|stamp| format!("{}: {}", stamp.author, stamp.blocks.first().map_or("", |b| b.text.as_str())))
                .collect();
            assert_eq!(comments, ["Ada Lovelace: Which Monday?"], "{comments:?}");
            let changes: Vec<String> = blocks
                .iter()
                .flat_map(|block| block.marks.iter())
                .filter(|mark| mark.name == "ins" || mark.name == "del")
                .filter_map(|mark| mark.value.as_str())
                .filter_map(tilo_doc_codecs::rich::change_stamp)
                .map(|stamp| stamp.author)
                .collect();
            assert_eq!(changes, ["Grace Hopper", "Grace Hopper"], "{changes:?}");
            assert!(
                blocks
                    .iter()
                    .any(|block| block.text.contains("A line written in Tilo.")),
                "the words written here are in the file: {blocks:?}"
            );
        }

        phase a_save_that_fails_says_why_and_a_second_try_saves;
        {
            let writer = Writer::new();
            let file = chosen(&writer.device, "Note.docx", DOCX, &a_word_file(), true);
            writer.one(
                "open_document",
                vec![Value::resource(&writer.doc), Value::file(file)],
            );
            writer.one(
                "append_paragraph",
                vec![Value::resource(&writer.doc), Value::text("Written.")],
            );
            writer.device.refusing_writes(Some("the disk is full"));
            writer.one("save", vec![Value::resource(&writer.doc)]);
            assert_eq!(
                writer.text("notice"),
                "Couldn’t save Note.docx: the disk is full",
                "the page says why it could not be saved"
            );
            assert!(
                writer.device.written_back("Note.docx").is_none(),
                "nothing was written"
            );
            // The page shows it as a save that failed, over the words, until it is dismissed.
            let view = writer.window();
            let shown = dump(view.tree());
            assert!(
                shown.contains("The document could not be saved")
                    && shown.contains("Couldn’t save Note.docx: the disk is full"),
                "{shown}"
            );
            // The words are kept, and asking again tries again.
            assert!(writer.body().contains("Written."));
            writer.device.refusing_writes(None);
            writer.one("save", vec![Value::resource(&writer.doc)]);
            assert_eq!(writer.text("notice"), "");
            assert!(
                writer.device.written_back("Note.docx").is_some(),
                "the second try wrote the file"
            );
        }

        phase a_page_open_to_view_only_is_not_replaced_and_cannot_be_saved;
        {
            let writer = Writer::new();
            let file = chosen(&writer.device, "Read only.docx", DOCX, &a_word_file(), false);
            writer.one(
                "open_document",
                vec![Value::resource(&writer.doc), Value::file(file)],
            );
            assert!(flag(&writer, "view_only"), "a file not opened for writing is viewed");
            assert!(writer.body().contains("The plan holds"));
            let other = chosen(
                &writer.device,
                "Other.md",
                "text/markdown",
                b"# Other\n\nWords.\n",
                true,
            );
            assert!(
                writer.refused(
                    "open_document",
                    vec![Value::resource(&writer.doc), Value::file(other)],
                ),
                "opening a file into a page open to view only does not import it"
            );
            assert_eq!(writer.text("title"), "Read only");
            assert!(
                writer.refused("save", vec![Value::resource(&writer.doc)]),
                "a page open to view only is not saved over its file"
            );
            // The window says why, and its editor takes no words.
            let view = writer.window();
            assert!(
                dump(view.tree()).contains("This document is open to view only"),
                "{}",
                dump(view.tree())
            );
            assert_eq!(
                opt_bool_prop(&view, "ui.BlockEditor", "read_only"),
                Some(true)
            );
        }

        phase the_window_opens_every_kind_the_writer_reads_and_a_writable_file;
        {
            let writer = Writer::new();
            let file = chosen(&writer.device, "Note.docx", DOCX, &a_word_file(), true);
            writer.device.pick(vec![file]);
            let mut view = writer.window();
            let open = menu_item(&view, "File", "Open…");
            view.fire(&open, "choose").unwrap();
            view.poll_patches().unwrap();
            let asked = writer.device.asked();
            assert_eq!(asked.len(), 1, "{asked:?}");
            assert!(asked[0].edit, "the chooser opens the file for writing too");
            for media in [
                DOCX,
                "application/vnd.oasis.opendocument.text",
                "application/rtf",
                "text/html",
                "text/markdown",
                "text/plain",
            ] {
                assert!(
                    asked[0].accept.iter().any(|one| one == media),
                    "the chooser lists {media}: {:?}",
                    asked[0].accept
                );
            }
            assert_eq!(writer.text("title"), "Note");
            assert!(!flag(&writer, "view_only"));
        }

        phase a_chooser_that_answers_nothing_says_why;
        {
            let writer = Writer::new();
            writer
                .device
                .refusing_chooser(Some("nobody is at this computer to choose a file"));
            let mut view = writer.window();
            let open = menu_item(&view, "File", "Open…");
            let refused = view.fire(&open, "choose").unwrap_err();
            assert!(
                format!("{refused}").contains("nobody is at this computer to choose a file"),
                "the chooser's reason reaches the window: {refused:?}"
            );
            // Save on a page that is no file yet asks with the same chooser, and the page says
            // why it could not be saved.
            writer.device.pick(Vec::new());
            let save = menu_item(&view, "File", "Save as Word (.docx)…");
            view.fire(&save, "choose").unwrap();
            view.poll_patches().unwrap();
            assert!(
                writer
                    .text("notice")
                    .contains("nobody is at this computer to choose a file"),
                "the chooser's reason reaches the page: {}",
                writer.text("notice")
            );
            assert!(writer.text("notice").starts_with("Couldn’t save"));

            // Starting over retires that warning. A refusal on the new page still appears.
            let letter = menu_item(&view, "File", "Start from a letter");
            view.fire(&letter, "choose").unwrap();
            view.poll_patches().unwrap();
            assert_eq!(writer.text("started"), "letter");
            assert_eq!(writer.text("notice"), "");
            assert!(!dump(view.tree()).contains("The document could not be saved"));

            let save = menu_item(&view, "File", "Save");
            view.fire(&save, "choose").unwrap();
            view.poll_patches().unwrap();
            assert!(writer.text("notice").contains("nobody is at this computer"));
            assert!(writer.text("source").is_empty());
        }

        phase a_save_as_binds_the_page_to_the_file_it_was_saved_as;
        {
            let writer = Writer::new();
            writer.one(
                "replace_body",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("# Notes\n\nFirst words."),
                ],
            );
            writer.one("set_proofing", vec![Value::resource(&writer.doc)]);
            writer.device.saving_to(Some("/run/tilo/chosen/records/Notes.docx"));
            let mut view = writer.window();
            let save_as = menu_item(&view, "File", "Save as Word (.docx)…");
            view.fire(&save_as, "choose").unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                writer.text("source"),
                "/run/tilo/chosen/records/Notes.docx",
                "the page is the file the person saved it as"
            );
            assert_eq!(writer.text("source_name"), "Notes.docx");
            assert_eq!(writer.text("format"), "docx");

            // Save now writes that file back, without asking.
            writer.one(
                "append_paragraph",
                vec![Value::resource(&writer.doc), Value::text("More words.")],
            );
            writer.one("save", vec![Value::resource(&writer.doc)]);
            let written = writer
                .device
                .written_back("Notes.docx")
                .expect("Save writes the file the page was bound to");
            assert!(written.starts_with(b"PK"), "a Word file was written");
            let blocks = tilo_doc_codecs::rich::blocks_of_document("docx", &written)
                .expect("the saved file reads");
            assert!(
                blocks.iter().any(|block| block.text.contains("More words.")),
                "the words written after the save are in the file"
            );

            // A save the person closed leaves the page as it was.
            let writer = Writer::new();
            writer.one(
                "replace_body",
                vec![Value::resource(&writer.doc), Value::text("# Kept")],
            );
            writer.device.saving_to(Some("/run/tilo/chosen/records/Kept.docx"));
            writer.device.cancel_next_save();
            let mut view = writer.window();
            let save_as = menu_item(&view, "File", "Save as Word (.docx)…");
            view.fire(&save_as, "choose").unwrap();
            view.poll_patches().unwrap();
            assert_eq!(writer.text("source"), "", "nothing was written to bind to");
        }

        phase the_pages_own_spelling_is_on_or_off_and_in_its_language;
        {
            let writer = Writer::new();
            let mut view = writer.window();
            assert_eq!(
                opt_bool_prop(&view, "ui.BlockEditor", "spellcheck"),
                Some(true),
                "a document checks spelling as the person types"
            );
            assert_eq!(
                opt_text_prop(&view, "ui.BlockEditor", "spell_language"),
                None,
                "in the person's own language"
            );
            writer.one(
                "set_proofing",
                vec![
                    Value::resource(&writer.doc),
                    Value::Bool(false),
                    Value::text("de-DE"),
                ],
            );
            view.poll_patches().unwrap();
            assert_eq!(
                opt_bool_prop(&view, "ui.BlockEditor", "spellcheck"),
                Some(false),
                "the document turns checking off for itself"
            );
            assert_eq!(
                opt_text_prop(&view, "ui.BlockEditor", "spell_language").as_deref(),
                Some("de-DE"),
                "and says which dictionary it is written in"
            );

            // The dictionaries this device has, offered by name: the person picks one rather
            // than typing a tag.
            let styles = control(&view, "ui.ToolbarButton", "Styles");
            view.press(&styles).unwrap();
            view.poll_patches().unwrap();
            assert!(
                dump(view.tree()).contains("Your own language"),
                "the page names the dictionary it uses: {}",
                dump(view.tree())
            );
            let english = menu_item(&view, "Your own language", "en_US");
            view.fire(&english, "choose").unwrap();
            view.poll_patches().unwrap();
            assert_eq!(writer.text("spell_language"), "en_US");
            assert_eq!(
                opt_text_prop(&view, "ui.BlockEditor", "spell_language").as_deref(),
                Some("en_US")
            );
            assert!(
                dump(view.tree()).contains("en_US"),
                "the page names the dictionary it now uses: {}",
                dump(view.tree())
            );
        }

        phase a_save_returns_the_parts_the_page_never_shows_to_its_file;
        {
            let writer = Writer::new();
            let file = chosen(
                &writer.device,
                "Report.docx",
                DOCX,
                &a_word_file_with_parts(),
                true,
            );
            writer.one(
                "open_document",
                vec![Value::resource(&writer.doc), Value::file(file)],
            );
            writer.one(
                "append_paragraph",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("A line written in Tilo."),
                ],
            );
            writer.one("save", vec![Value::resource(&writer.doc)]);
            let saved = writer
                .device
                .written_back("Report.docx")
                .expect("the file was written back where it was read");
            let (document, _) =
                tilo_doc_codecs::convert::import("docx", &saved).expect("a Word file");
            let snapshot = document.as_ref().materialize();
            assert_eq!(
                snapshot.header.first().map(|block| block.text.as_str()),
                Some("Quarterly report"),
                "the header is kept"
            );
            assert_eq!(
                snapshot.footer.first().map(|block| block.text.as_str()),
                Some("Confidential"),
                "the footer is kept"
            );
            assert!(
                snapshot
                    .notes
                    .iter()
                    .flat_map(|note| note.blocks.iter())
                    .any(|block| block.text.contains("Monday is the planned day")),
                "the footnote is kept: {:?}",
                snapshot.notes
            );
            assert!(
                snapshot
                    .bookmarks
                    .iter()
                    .any(|bookmark| bookmark.name == "plan"),
                "the bookmark is kept: {:?}",
                snapshot.bookmarks
            );
            assert_eq!(snapshot.columns, 2, "the page setup is kept");
            assert_eq!(
                snapshot
                    .blocks
                    .iter()
                    .filter(|block| block.kind == "image")
                    .count(),
                1,
                "the picture keeps its place in the words: {:?}",
                snapshot.blocks
            );
            assert!(
                snapshot
                    .blocks
                    .iter()
                    .any(|block| block.text.contains("A line written in Tilo.")),
                "the words written here are saved: {:?}",
                snapshot.blocks
            );
            assert_eq!(writer.text("notice"), "", "the save says nothing went wrong");
        }

        phase a_comment_written_here_goes_into_the_saved_file_and_reopens_once;
        {
            let writer = Writer::new();
            let file = chosen(&writer.device, "Note.docx", DOCX, &a_word_file(), true);
            writer.one(
                "open_document",
                vec![Value::resource(&writer.doc), Value::file(file)],
            );
            let InvokeOutcome::Done(Value::Ref(comment)) = writer.call(
                "comment_on",
                vec![
                    Value::resource(&writer.doc),
                    Writer::words("We ship Tuesday, not Monday."),
                    Value::text("\u{b6}2"),
                    Value::Int(3),
                    Value::Int(7),
                ],
            ) else {
                panic!("the comment is the answer");
            };
            writer.discuss(
                "reply",
                vec![Value::Ref(comment), Writer::words("Agreed: Tuesday.")],
            );
            let marked = rich_body(&writer);
            writer.device.refusing_writes(Some("the disk is full"));
            writer.one("save", vec![Value::resource(&writer.doc)]);
            assert!(writer.text("notice").contains("the disk is full"));
            assert!(writer.device.written_back("Note.docx").is_none());
            assert_eq!(rich_body(&writer), marked);
            writer.device.refusing_writes(None);
            writer.one("save", vec![Value::resource(&writer.doc)]);
            assert_eq!(writer.text("notice"), "");
            let saved = writer
                .device
                .written_back("Note.docx")
                .expect("the file was written back where it was read");
            let blocks = tilo_doc_codecs::rich::blocks_of_document("docx", &saved)
                .expect("the saved file is a Word file");
            let stamps: Vec<(String, String, Vec<String>)> = blocks
                .iter()
                .flat_map(|block| block.marks.iter())
                .filter(|mark| mark.name == tilo_doc::schema::MARK_COMMENT)
                .filter_map(|mark| mark.value.as_str())
                .filter_map(tilo_doc_codecs::rich::comment_stamp)
                .map(|stamp| {
                    let said = |blocks: &Vec<tilo_doc::snapshot::BlockView>| {
                        blocks
                            .iter()
                            .map(|block| block.text.clone())
                            .collect::<Vec<_>>()
                            .join(" ")
                    };
                    (
                        stamp.author,
                        said(&stamp.blocks),
                        stamp.replies.iter().map(|reply| said(&reply.blocks)).collect(),
                    )
                })
                .collect();
            assert_eq!(stamps.len(), 2, "one original and one new thread: {stamps:?}");
            assert!(
                stamps.iter().any(|(_, said, answers)| said
                    == "We ship Tuesday, not Monday."
                    && answers == &["Agreed: Tuesday.".to_owned()]),
                "the comment and its answer are in the file: {stamps:?}"
            );
            assert!(
                stamps
                    .iter()
                    .any(|(author, said, _)| author == "Ada Lovelace" && said == "Which Monday?"),
                "the comment the file brought is still in it: {stamps:?}"
            );

            // Reopened, the comments the file carries are the threads the page holds once: the
            // one made here is listed as its thread, not again as something the file brought.
            writer.one(
                "open_document",
                vec![
                    Value::resource(&writer.doc),
                    Value::file(chosen(&writer.device, "Note.docx", DOCX, &saved, true)),
                ],
            );
            let reopened = rich_body(&writer);
            assert_eq!(
                reopened.blocks.iter().flat_map(|b| &b.marks)
                    .filter(|m| m.name == tilo_doc::schema::MARK_COMMENT).count(),
                2,
                "reopening keeps exactly the two anchored comments"
            );
            let view = writer.window();
            let comments = control(&view, "ui.ToolbarButton", "Comment");
            view.press(&comments).unwrap();
            let view = writer.window();
            let shown = texts(&view);
            assert!(
                shown.iter().any(|text| text.contains("Which Monday?")),
                "the file's own comment lists: {shown:?}"
            );
            assert!(
                !shown.iter().any(|text| text == "We ship Tuesday, not Monday."),
                "the thread made here is not listed again as something the file brought: {shown:?}"
            );
        }
    }

    tilo_test_env::scenario! {
        fn e2e_word_processor_changes;

        phase a_change_the_page_records_is_stamped_with_who_made_it;
        {
            let writer = Writer::new();
            writer.one(
                "set_recording",
                vec![Value::resource(&writer.doc), Value::Bool(true)],
            );
            let mut view = writer.window();
            let editor = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
            let base = tilolang_runtime::rich::wire_of(&rich_body(&writer));
            view.edit_rich(&editor, &gesture(&base, &["The plan holds."], true))
                .unwrap();
            view.poll_patches().unwrap();
            assert_eq!(writer.body(), "The plan holds.", "the words are the page's");
            let changes = recorded(&writer);
            assert_eq!(changes.len(), 1, "one change: {changes:?}");
            let (kind, words, stamp) = &changes[0];
            assert_eq!(kind, "ins", "the words written are an insertion");
            assert_eq!(words, "The plan holds.");
            assert_eq!(stamp.author, "Ada", "the member as the workspace names them");
            assert_eq!(stamp.identity, "me", "and which member that is");
            assert_eq!(stamp.date, "2026-11-24T09:00:00Z", "and when");

            // The review panel lists it with who made it, and offers the choice of recording.
            // The editor reports the changes it holds as a window's control does, with each
            // change's id, whether it removed words, and the words it covers.
            let (_, _, stamp) = &changes[0];
            let reported = serde_json::to_string(stamp).expect("the stamp reads as JSON");
            view.fire_with(
                &editor,
                "changes",
                Some(&Value::List(vec![
                    Value::List(vec![Value::text(reported)]),
                    Value::List(vec![Value::Int(0)]),
                ])),
            )
            .unwrap();
            view.fire_with(
                &editor,
                "change_words",
                Some(&Value::List(vec![Value::text("The plan holds.")])),
            )
            .unwrap();
            let review = control(&view, "ui.ToolbarButton", "Review");
            view.press(&review).unwrap();
            view.poll_patches().unwrap();
            let shown = texts(&view);
            assert!(
                shown.iter().any(|text| text == "Ada"),
                "the panel names who made the change: {shown:?}"
            );
            assert!(
                shown.iter().any(|text| text == "Inserted “The plan holds.”"),
                "and quotes what it did: {shown:?}"
            );
            let toggle = of_kind(view.tree(), "ui.Toggle")
                .into_iter()
                .find(|toggle| toggle.props.get("label") == Some(&Value::text("Record changes")));
            assert!(
                toggle.is_some(),
                "the panel offers to go on recording:\n{}",
                dump(view.tree())
            );

            // With recording off, what the person writes is no change of anyone's.
            writer.one(
                "set_recording",
                vec![Value::resource(&writer.doc), Value::Bool(false)],
            );
            let base = tilolang_runtime::rich::wire_of(&rich_body(&writer));
            view.edit_rich(
                &editor,
                &gesture(&base, &["The plan holds. And more."], false),
            )
            .unwrap();
            assert_eq!(writer.body(), "The plan holds. And more.");
            assert_eq!(
                recorded(&writer).len(),
                1,
                "only the first gesture is recorded: a document that records nothing marks nothing"
            );
        }

        phase two_members_editing_apart_keep_their_own_stamps;
        {
            let writer = Writer::new();
            writer.one(
                "replace_body",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("First.\n\nSecond."),
                ],
            );
            writer.one(
                "set_recording",
                vec![Value::resource(&writer.doc), Value::Bool(true)],
            );
            let base = tilolang_runtime::rich::wire_of(&rich_body(&writer));
            let mut ada = writer.window();
            let mut ben_view = writer
                .rt
                .open_view(
                    &ben(),
                    &writer.app.view("writer"),
                    vec![Value::resource(&writer.doc)],
                )
                .unwrap();
            let ada_editor = of_kind(ada.tree(), "ui.BlockEditor")[0].key.clone();
            let ben_editor = of_kind(ben_view.tree(), "ui.BlockEditor")[0].key.clone();
            ada.edit_rich(
                &ada_editor,
                &gesture(&base, &["First.", "Second, as Ada left it."], true),
            )
            .unwrap();
            ada.poll_patches().unwrap();
            // Ben's gesture was made against the text as it was before Ada's edit reached him.
            ben_view
                .edit_rich(
                    &ben_editor,
                    &gesture(&base, &["First, as Ben left it.", "Second."], true),
                )
                .unwrap();
            ben_view.poll_patches().unwrap();
            let body = writer.body();
            assert!(
                body.contains("First, as Ben left it."),
                "Ben's change stands: {body}"
            );
            assert!(
                body.contains("Second, as Ada left it."),
                "Ada's change stands too: {body}"
            );
            let changes = recorded(&writer);
            let inserted: Vec<(&str, &str, &str)> = changes
                .iter()
                .filter(|(kind, _, _)| kind == "ins")
                .map(|(_, words, stamp)| {
                    (words.as_str(), stamp.author.as_str(), stamp.identity.as_str())
                })
                .collect();
            assert!(
                inserted.iter().any(|(words, author, identity)| {
                    words.contains("as Ada left it") && *author == "Ada" && *identity == "me"
                }),
                "Ada's words are stamped as hers: {inserted:?}"
            );
            assert!(
                inserted.iter().any(|(words, author, identity)| {
                    words.contains("as Ben left it") && *author == "Ben" && *identity == "ben"
                }),
                "Ben's words are stamped as his: {inserted:?}"
            );
        }

        phase accepting_and_rejecting_a_change_is_one_step_the_person_takes_back;
        {
            let writer = Writer::new();
            writer.one(
                "set_recording",
                vec![Value::resource(&writer.doc), Value::Bool(true)],
            );
            let mut view = writer.window();
            let editor = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
            let base = tilolang_runtime::rich::wire_of(&rich_body(&writer));
            view.edit_rich(&editor, &gesture(&base, &["The cat sat."], true))
                .unwrap();
            view.poll_patches().unwrap();
            let base = tilolang_runtime::rich::wire_of(&rich_body(&writer));
            view.edit_rich(&editor, &gesture(&base, &["The dog sat."], true))
                .unwrap();
            view.poll_patches().unwrap();
            assert!(writer.body().contains("cat"), "the words removed are kept until answered");

            // Accepting every change is one change of the document, which the person takes back
            // as one step.
            let before = writer.rt.history(&writer.doc.doc).unwrap().len();
            writer.one("accept_change", vec![Value::resource(&writer.doc)]);
            let history = writer.rt.history(&writer.doc.doc).unwrap();
            let accepting = history.last().expect("the accept is a change");
            assert_eq!(
                accepting.action,
                writer.app.action("accept_change"),
                "accepting is the app's own action, named in the document's history"
            );
            assert_eq!(
                history.len(),
                before.saturating_add(1),
                "accepting is one change, which one undo takes back"
            );
            assert_eq!(writer.body(), "The dog sat.", "the change reads as words");
            assert!(
                recorded(&writer).is_empty(),
                "no change stands once it is accepted: {:?} in {:?}",
                recorded(&writer),
                rich_body(&writer)
            );

            // Rejecting one takes the words it wrote away and brings back the words it removed.
            let base = tilolang_runtime::rich::wire_of(&rich_body(&writer));
            view.edit_rich(&editor, &gesture(&base, &["The dog sat loudly."], true))
                .unwrap();
            view.poll_patches().unwrap();
            assert!(writer.body().contains("loudly"));
            writer.one("reject_change", vec![Value::resource(&writer.doc)]);
            assert_eq!(writer.body(), "The dog sat.", "the rejected words are gone");
            assert!(recorded(&writer).is_empty(), "{:?}", recorded(&writer));
        }

        phase the_file_keeps_the_recording_and_the_changes_it_was_written_with;
        {
            let writer = Writer::new();
            writer.one(
                "set_recording",
                vec![Value::resource(&writer.doc), Value::Bool(true)],
            );
            let mut view = writer.window();
            let editor = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
            let base = tilolang_runtime::rich::wire_of(&rich_body(&writer));
            view.edit_rich(&editor, &gesture(&base, &["The plan holds."], true))
                .unwrap();
            view.poll_patches().unwrap();
            let file = file_of(
                writer.call(
                    "export_document",
                    vec![Value::resource(&writer.doc), Value::text("docx")],
                ),
            );
            let bytes = writer.device.read(&file.hash).expect("the file is kept");
            assert!(
                tilo_doc_codecs::rich::tracks_changes("docx", &bytes),
                "the file records the changes its writers make"
            );
            let read = tilo_doc_codecs::rich::blocks_of_document("docx", &bytes)
                .expect("the file reads");
            let stamps: Vec<tilo_doc_codecs::rich::ChangeStamp> = read
                .iter()
                .flat_map(|block| block.marks.iter())
                .filter_map(|mark| mark.value.as_str())
                .filter_map(tilo_doc_codecs::rich::change_stamp)
                .collect();
            assert!(
                stamps.iter().any(|stamp| stamp.author == "Ada"),
                "the file names the member who made the change: {stamps:?}"
            );

            // A file opened with recording on sets the page to go on recording.
            writer.one(
                "open_document",
                vec![
                    Value::resource(&writer.doc),
                    Value::file(chosen(&writer.device, "Plan.docx", DOCX, &bytes, true)),
                ],
            );
            assert_eq!(
                writer.rt.read(&writer.doc, "record_changes").unwrap(),
                Value::Bool(true),
                "the page goes on recording, as the file did"
            );
        }

        phase bidirectional_docx_and_odt_projections_sync_and_detect_conflicts;
        {
            use std::cell::RefCell;
            use std::collections::BTreeMap;
            use std::rc::Rc;
            use tilolang_runtime::files::{Entry, FileTarget, FilesHost};

            #[derive(Clone, Default)]
            struct MemDisk {
                files: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
            }

            impl FilesHost for MemDisk {
                fn list(&self, _path: &str) -> Result<Vec<Entry>, String> {
                    Ok(Vec::new())
                }
                fn stat(&self, _path: &str) -> Result<Option<Entry>, String> {
                    Ok(None)
                }
                fn read(&self, path: &str) -> Result<Vec<u8>, String> {
                    self.files
                        .borrow()
                        .get(path)
                        .cloned()
                        .ok_or_else(|| format!("not found: {path}"))
                }
                fn write(&self, path: &str, bytes: &[u8]) -> Result<Entry, String> {
                    self.files
                        .borrow_mut()
                        .insert(path.to_owned(), bytes.to_vec());
                    Ok(Entry {
                        name: path.rsplit('/').next().unwrap_or(path).to_owned(),
                        path: path.to_owned(),
                        folder: false,
                        size: i64::try_from(bytes.len()).unwrap_or(0),
                        modified: 0,
                        hidden: false,
                    })
                }
                fn remove(&self, path: &str) -> Result<bool, String> {
                    Ok(self.files.borrow_mut().remove(path).is_some())
                }
                fn watch(&self, _path: &str, _run: &str) -> Result<String, String> {
                    Err("unused".to_owned())
                }
                fn open(&self, _file: FileTarget<'_>) -> Result<(), String> {
                    Ok(())
                }
            }

            let is_ok = |outcome: &InvokeOutcome| {
                matches!(outcome, InvokeOutcome::Done(Value::Enum(e)) if e.variant == "ok")
            };
            let is_err = |outcome: &InvokeOutcome| {
                matches!(outcome, InvokeOutcome::Done(Value::Enum(e)) if e.variant == "err")
            };

            let writer = Writer::new();
            let disk = MemDisk::default();
            writer.rt.set_device_files(disk.clone());

            writer.one(
                "append_paragraph",
                vec![Value::resource(&writer.doc), Value::text("Initial plan text.")],
            );

            // Project the same Document simultaneously as both .docx and .odt.
            let res_docx = writer.call(
                "project_to",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("Reports/Plan.docx"),
                    Value::Bool(true),
                ],
            );
            assert!(is_ok(&res_docx), "project_to .docx succeeded: {res_docx:?}");
            let res_odt = writer.call(
                "project_to",
                vec![
                    Value::resource(&writer.doc),
                    Value::text("Reports/Plan.odt"),
                    Value::Bool(true),
                ],
            );
            assert!(is_ok(&res_odt), "project_to .odt succeeded: {res_odt:?}");

            let docx_bytes = disk
                .files
                .borrow()
                .get("Reports/Plan.docx")
                .cloned()
                .expect("Plan.docx was written");
            let odt_bytes = disk
                .files
                .borrow()
                .get("Reports/Plan.odt")
                .cloned()
                .expect("Plan.odt was written");
            assert!(
                tilo_doc_codecs::convert::markdown_of("docx", &docx_bytes)
                    .unwrap()
                    .contains("Initial plan text.")
            );
            assert!(
                tilo_doc_codecs::convert::markdown_of("odt", &odt_bytes)
                    .unwrap()
                    .contains("Initial plan text.")
            );

            // Edit Document locally -> sync_all_projections pushes outward to both .docx and .odt.
            writer.one(
                "append_paragraph",
                vec![Value::resource(&writer.doc), Value::text("Added inside Writer.")],
            );
            writer.one("sync_all_projections", vec![Value::resource(&writer.doc)]);
            let odt_after_push = disk
                .files
                .borrow()
                .get("Reports/Plan.odt")
                .cloned()
                .expect("Plan.odt updated");
            assert!(
                tilo_doc_codecs::convert::markdown_of("odt", &odt_after_push)
                    .unwrap()
                    .contains("Added inside Writer.")
            );

            // Simulate LibreOffice editing Reports/Plan.odt externally -> sync_all_projections pulls inward.
            let external_blocks =
                tilo_doc_codecs::rich::blocks_of_markdown("Initial plan text.\n\nEdited in LibreOffice.")
                    .unwrap();
            let external_odt =
                tilo_doc_codecs::rich::document_of_blocks(&external_blocks, "odt").unwrap();
            disk.files
                .borrow_mut()
                .insert("Reports/Plan.odt".to_owned(), external_odt);
            writer.one("sync_all_projections", vec![Value::resource(&writer.doc)]);
            assert!(
                writer.body().contains("Edited in LibreOffice."),
                "external .odt edit pulled into Document: {}",
                writer.body()
            );

            // Verify 3-way conflict detection when both Document and Reports/Plan.docx change.
            let projs = match writer.rt.read(&writer.doc, "projections").unwrap() {
                Value::List(items) => items,
                other => panic!("expected projections list, got {other:?}"),
            };
            let docx_proj = projs
                .iter()
                .find_map(|v| match v {
                    Value::Ref(r)
                        if writer.rt.read(&r.target, "format").ok()
                            == Some(Value::text("docx")) =>
                    {
                        Some(r.target.clone())
                    }
                    _ => None,
                })
                .expect("docx projection exists");
            // First sync docx so both sides share a clean baseline.
            writer.one(
                "push_projection",
                vec![Value::resource(&writer.doc), Value::resource(&docx_proj)],
            );
            // Now modify both Document and disk file.
            writer.one(
                "append_paragraph",
                vec![Value::resource(&writer.doc), Value::text("Local Writer edit.")],
            );
            let ext_docx_blocks =
                tilo_doc_codecs::rich::blocks_of_markdown("External Word edit.").unwrap();
            let ext_docx =
                tilo_doc_codecs::rich::document_of_blocks(&ext_docx_blocks, "docx").unwrap();
            disk.files
                .borrow_mut()
                .insert("Reports/Plan.docx".to_owned(), ext_docx);
            let conflict_res = writer.call(
                "sync_projection",
                vec![Value::resource(&writer.doc), Value::resource(&docx_proj)],
            );
            assert!(
                is_err(&conflict_res),
                "two-sided edit must report conflict: {conflict_res:?}"
            );
            assert_eq!(
                writer.rt.read(&docx_proj, "state").unwrap(),
                Value::text("conflict")
            );
            // Resolving via push_projection restores synced state and writes Writer's version.
            let resolved = writer.call(
                "push_projection",
                vec![Value::resource(&writer.doc), Value::resource(&docx_proj)],
            );
            assert!(is_ok(&resolved), "push_projection resolves conflict: {resolved:?}");
            assert_eq!(
                writer.rt.read(&docx_proj, "state").unwrap(),
                Value::text("synced")
            );
        }
    }
}
