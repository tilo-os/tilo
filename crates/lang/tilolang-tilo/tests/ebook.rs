//! The books app (`apps/tl/ebook/app.tl`) end to end: an EPUB opened from a file into its
//! chapters, the passages a reader marks, the palettes and the page's setting, a search of
//! Project Gutenberg and a book downloaded from it, and the library's and a book's windows.

#[cfg(test)]
mod cases {
    use crate::common::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tilolang_runtime::run::WebRequest;
    use tilolang_runtime::web::{WebReply, WebTransport};
    use tilolang_runtime::{
        Actor, InvokeOutcome, ResourceRef, Runtime, UiNode, Value, ViewInstance,
    };

    const SOURCE: &str = include_str!("../../../../apps/tl/ebook/app.tl");

    /// The book the tests open, as base64 text the repository may hold: three chapters, its own
    /// title, author and language.
    const TIDEGLASS_BASE64: &str = include_str!("fixtures/tideglass.epub.b64");

    /// The session app, as far as the books app needs it: opening a resource's window. A tilolang
    /// package cannot name an action `open` (a built-in's name is taken), so the stand-in
    /// declares `open_window` and is published under the name the session's native surface uses.
    /// The workspace package, as far as this app needs it: its `use` of the people a workspace
    /// has. A stand-in carries the name the import names.
    const WORKSPACE_SOURCE: &str = r#"app tilo.workspace "Workspace"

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

    const SESSION_SOURCE: &str = r#"app so.tilo.session "Session"
action open_window(resource: host.Resource) {
}
"#;

    /// Another book a watched folder holds, as base64 text.
    const SALTROAD_BASE64: &str = include_str!("fixtures/saltroad.epub.b64");

    /// [`SALTROAD_BASE64`] as the EPUB bytes a device holds.
    fn saltroad() -> Vec<u8> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(SALTROAD_BASE64.trim())
            .expect("the fixture is base64")
    }

    /// [`TIDEGLASS_BASE64`] as the EPUB bytes a device holds.
    fn tideglass() -> Vec<u8> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(TIDEGLASS_BASE64.trim())
            .expect("the fixture is base64")
    }

    /// The answer Project Gutenberg's search gives for one book, as gutendex answers it.
    const SEARCH: &str = r#"{"count":1,"results":[{"title":"The Tide Glass","authors":[{"name":"Ada Ferrer"}],"languages":["en"],"summaries":["A glass holds the sea."],"subjects":["Sea stories"],"formats":{"image/jpeg":"https://www.gutenberg.org/cache/epub/1/cover.jpg","application/epub+zip":"https://www.gutenberg.org/ebooks/1.epub"}}]}"#;

    /// What a device's content store and network said: the files it keeps, and the requests it
    /// What a path on the device's disk holds: whether it is a folder, and its bytes.
    type DiskEntry = (bool, Vec<u8>);

    /// answered.
    #[derive(Clone, Default)]
    struct Device {
        files: Files,
        requests: Rc<RefCell<Vec<WebRequest>>>,
        next_reply: Rc<RefCell<Option<WebReply>>>,
        /// The device's disk: each path it holds, and whether it is a folder.
        disk: Rc<RefCell<std::collections::BTreeMap<String, DiskEntry>>>,
        unreadable: Rc<RefCell<Option<String>>>,
        /// The folders the app asked to watch, by path, with the action each runs.
        watches: Rc<RefCell<Vec<(String, String)>>>,
        clip: Clipboard,
    }

    impl Device {
        /// Put the file `name` in the folder `folder`, keeping the folder itself.
        fn put(&self, folder: &str, name: &str, bytes: &[u8]) {
            let mut disk = self.disk.borrow_mut();
            disk.insert(folder.to_owned(), (true, Vec::new()));
            disk.insert(format!("{folder}/{name}"), (false, bytes.to_vec()));
        }

        fn watches(&self) -> Vec<(String, String)> {
            self.watches.borrow().clone()
        }

        fn reply_once(&self, status: u16, body: &str) {
            *self.next_reply.borrow_mut() = Some(WebReply {
                status,
                status_text: String::new(),
                headers: Vec::new(),
                body: body.as_bytes().to_vec(),
            });
        }

        fn requests(&self) -> Vec<String> {
            self.requests
                .borrow()
                .iter()
                .map(|request| request.url.clone())
                .collect()
        }
    }

    impl tilolang_runtime::files::FilesHost for Device {
        fn list(&self, path: &str) -> Result<Vec<tilolang_runtime::files::Entry>, String> {
            let disk = self.disk.borrow();
            let Some((folder, _)) = disk.get(path) else {
                return Err(format!("`{path}` is not a folder on this device"));
            };
            if !folder {
                return Err(format!("`{path}` is not a folder"));
            }
            let prefix = format!("{path}/");
            Ok(disk
                .iter()
                .filter_map(|(at, (is_folder, bytes))| {
                    let name = at.strip_prefix(&prefix)?;
                    if name.contains('/') {
                        return None;
                    }
                    Some(tilolang_runtime::files::Entry {
                        name: name.to_owned(),
                        path: at.clone(),
                        folder: *is_folder,
                        size: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
                        modified: 0,
                        hidden: name.starts_with('.'),
                    })
                })
                .collect())
        }

        fn stat(&self, path: &str) -> Result<Option<tilolang_runtime::files::Entry>, String> {
            let entry = self
                .list(path.rsplit_once('/').map_or("", |(folder, _)| folder))
                .unwrap_or_default()
                .into_iter()
                .find(|entry| entry.path == path);
            Ok(entry)
        }

        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            let disk = self.disk.borrow();
            if self.unreadable.borrow().as_deref() == Some(path) {
                return Err("File is unavailable".into());
            }
            match disk.get(path) {
                Some((false, bytes)) => Ok(bytes.clone()),
                Some((true, _)) => Err(format!("`{path}` is a folder")),
                None => Err(format!("`{path}` is not on this device")),
            }
        }

        fn watch(&self, path: &str, run: &str) -> Result<String, String> {
            self.watches
                .borrow_mut()
                .push((path.to_owned(), run.to_owned()));
            Ok(format!("watch:{path}"))
        }
    }

    impl tilolang_runtime::fonts::FontHost for Device {
        fn families(&self) -> Vec<String> {
            vec!["Our Serif".to_owned(), "Our Sans".to_owned()]
        }
    }

    impl WebTransport for Device {
        fn fetch(&self, request: &WebRequest) -> WebReply {
            self.requests.borrow_mut().push(request.clone());
            if let Some(reply) = self.next_reply.borrow_mut().take() {
                return reply;
            }
            if request.url.contains("gutendex.com") {
                return WebReply {
                    status: 200,
                    status_text: "OK".to_owned(),
                    headers: Vec::new(),
                    body: SEARCH.as_bytes().to_vec(),
                };
            }
            WebReply {
                status: 200,
                status_text: "OK".to_owned(),
                headers: Vec::new(),
                body: tideglass(),
            }
        }
    }

    struct Books {
        rt: Runtime,
        app: App,
        lib: ResourceRef,
        device: Device,
    }

    fn show_shelf(window: &mut ViewInstance) {
        // A full-height shelf opens on covers. Short windows default to a list.
        window.set_space("", tilolang_runtime::Space::from_rem(60.0, 48.0));
        window.poll_patches().unwrap();
        window.set_lazy_rows(false).unwrap();
    }

    // The reader reports the visible passage immediately and saves it when motion stops.
    fn settle_page(view: &ViewInstance, key: &str, position: [i64; 7]) {
        let visible = Value::List(position[..4].iter().copied().map(Value::Int).collect());
        view.fire_with(key, "showing", Some(&visible)).unwrap();
        let settled = Value::List(vec![
            Value::List(position.map(Value::Int).into()),
            Value::Float(0.0),
        ]);
        view.fire_with(key, "positioned", Some(&settled)).unwrap();
    }

    impl Books {
        fn load(
            store: ResourceStore,
            device: &Device,
            authority: &TestAuthority,
            ids: &tilolang::IdsLock,
        ) -> (Runtime, App) {
            let rt = Runtime::new(store, authority.clone()).unwrap();
            rt.set_blobs(device.files.clone());
            rt.set_web(device.clone());
            rt.set_clipboard(device.clip.clone());
            rt.set_fonts(device.clone());
            rt.set_device_files(device.clone());
            rt.set_clock(|| "2026-11-23T09:00:00Z".to_owned());
            let mut session = App::compile(SESSION_SOURCE, &[]);
            for action in &mut session.compiled.meta.actions {
                if action.name == "open_window" {
                    "open".clone_into(&mut action.name);
                }
            }
            session.load(&rt);
            let workspace = App::compile(WORKSPACE_SOURCE, &[]);
            workspace.load(&rt);
            let mut imports = vec![workspace.meta().clone(), session.meta().clone()];
            let platform = platform_named(SOURCE, &imports);
            imports.extend(platform.iter().cloned());
            let compiled = tilolang::compile_package(SOURCE, ids, &imports)
                .unwrap_or_else(|errors| panic!("{errors:#?}"));
            let app = App { compiled, platform };
            authority.trust(&app.load(&rt));
            (rt, app)
        }

        fn from_store(
            store: ResourceStore,
            device: &Device,
            existing: Option<ResourceRef>,
        ) -> Self {
            let authority = TestAuthority::new();
            let (rt, app) = Books::load(
                store,
                device,
                &authority,
                &tilolang::IdsLock::parse(include_str!("../../../../apps/tl/ebook/app.ids"))
                    .unwrap(),
            );
            let first = existing.is_none();
            let lib = existing.unwrap_or_else(|| rt.create_root("Library").unwrap());
            let books = Self {
                rt,
                app,
                lib,
                device: device.clone(),
            };
            if first {
                books.call("fill", vec![Value::resource(&books.lib)]);
            }
            books
        }

        fn new() -> Self {
            let authority = TestAuthority::new();
            let device = Device::default();
            let (rt, app) = Self::load(
                ResourceStore::in_memory(),
                &device,
                &authority,
                &tilolang::IdsLock::new(),
            );
            authority.grant_outside(&app.action("copy_passage"));
            let lib = rt.create_root("Library").unwrap();
            let books = Self {
                rt,
                app,
                lib,
                device,
            };
            // What the app's library starts with: the palettes a reader knows.
            books.call("fill", vec![Value::resource(&books.lib)]);
            books
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .unwrap_or_else(|error| panic!("{action}: {error:?}"))
        }

        fn args(&self, action: &str, given: &[(&str, Value)]) -> Vec<Value> {
            self.app.args(&self.rt, action, given)
        }

        /// Invokes `action` as `actor`, who is who it acts for: a person's press or an agent's
        /// call.
        fn call_as(&self, actor: &Actor, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt
                .invoke_action(actor, (id.as_str(), args))
                .unwrap_or_else(|error| panic!("{action}: {error:?}"))
        }

        /// The EPUB kept in this device's store as the file `name`.
        fn epub(&self, name: &str) -> Value {
            Value::file(
                self.device
                    .files
                    .keeping(name, "application/epub+zip", &tideglass()),
            )
        }

        fn open(&self) -> ResourceRef {
            returned_ref(self.call(
                "open_book",
                self.args(
                    "open_book",
                    &[
                        ("lib", Value::resource(&self.lib)),
                        ("file", self.epub("The Tide Glass.epub")),
                    ],
                ),
            ))
        }

        fn said(&self, at: &ResourceRef, field: &str) -> String {
            match self.rt.read(at, field).unwrap() {
                Value::Text(text) => text,
                other => panic!("{field} reads {other:?}"),
            }
        }

        /// What the person reading `book` is at, as their own progress record says: the field
        /// `chapter`, `block`, `page` or `place`.
        fn progress(&self, book: &ResourceRef, field: &str) -> serde_json::Value {
            let reg = self.rt.read(book, "progress").unwrap();
            let project = self.rt.project(&reg);
            project["items"][0]["fields"][field].clone()
        }

        fn window(&self, view: &str, args: Vec<Value>) -> ViewInstance {
            let mut window = self
                .rt
                .open_view(&me(), &self.app.view(view), args)
                .unwrap();
            if view == "library" {
                show_shelf(&mut window);
            } else {
                window.set_lazy_rows(false).unwrap();
            }
            window
        }

        fn book_window(&self, book: &ResourceRef) -> ViewInstance {
            self.window("book_page", vec![Value::resource(book)])
        }

        /// The books on the shelf, as their cards stand for them.
        fn opened_books(&self) -> Vec<ResourceRef> {
            let window = self.window("library", vec![Value::resource(&self.lib)]);
            of_kind(window.tree(), "ui.MediaCard")
                .iter()
                .filter_map(|card| match card.props.get("item") {
                    Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
                    _ => None,
                })
                .collect()
        }

        /// The one book an online search found, as its row stands for it.
        fn found_online(&self) -> ResourceRef {
            let found = self.rt.read(&self.lib, "found").unwrap();
            let window = self.window("found_books", vec![Value::resource(&self.lib), found]);
            of_kind(window.tree(), "ui.ListRow")
                .iter()
                .find_map(|row| match row.props.get("item") {
                    Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
                    _ => None,
                })
                .expect("a found book's row stands for it")
        }

        /// What the one mark of `book` says of `field`, as the store projects it.
        fn mark_field(&self, book: &ResourceRef, field: &str) -> serde_json::Value {
            let marks = self.rt.read(book, "marks").unwrap();
            self.rt.project(&marks)["items"][0]["fields"][field].clone()
        }

        /// The one mark of `book`'s open chapter, as its row stands for it.
        fn mark_of(&self, book: &ResourceRef) -> ResourceRef {
            let window = self.book_window(book);
            of_kind(window.tree(), "ui.ListRow")
                .iter()
                .filter(|row| matches!(row.props.get("item"), Some(Value::Ref(_))))
                .find_map(|row| match row.props.get("item") {
                    Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
                    _ => None,
                })
                .expect("a mark's row stands for it")
        }

        /// The face of the family `family`, read from the library's own collection.
        fn font_ref(&self, family: &str) -> ResourceRef {
            let fonts = self.rt.read(&self.lib, "fonts").unwrap();
            let project = self.rt.project(&fonts);
            let id = project["items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["fields"]["family"] == serde_json::json!(family))
                .and_then(|item| item["id"].as_str())
                .unwrap_or_else(|| panic!("no face of {family} in the reader's settings"))
                .to_owned();
            let ty = self
                .app
                .meta()
                .types
                .iter()
                .find(|declared| declared.name == "Font")
                .expect("the books app declares its faces")
                .id
                .clone();
            ResourceRef::parse_id(&id, ty).expect("a face's id is a resource id")
        }

        /// Whether the library holds a face of `family`.
        fn has_font(&self, family: &str) -> bool {
            let fonts = self.rt.read(&self.lib, "fonts").unwrap();
            let project = self.rt.project(&fonts);
            project["items"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|item| item["fields"]["family"] == serde_json::json!(family))
        }

        /// The face called `title` in the reader's settings, as its row stands for it.
        fn face(&self, title: &str) -> ResourceRef {
            let window = self.window("library_settings", vec![Value::resource(&self.lib)]);
            of_kind(window.tree(), "ui.ListRow")
                .into_iter()
                .find(|row| text_prop(row, "title") == title)
                .and_then(|row| match row.props.get("item") {
                    Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no face {title} in the reader's settings"))
        }

        /// A chapter of `book`, by the place its contents give it.
        fn chapter(&self, book: &ResourceRef, at: i64) -> ResourceRef {
            let window = self.book_window(book);
            of_kind(window.tree(), "ui.NavItem")
                .get(usize::try_from(at).unwrap_or(0))
                .and_then(|item| match item.props.get("item") {
                    Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no chapter {at} in the contents"))
        }
    }

    /// A count an option prop holds, however the prop carries it.
    fn number_prop(node: &UiNode, name: &str) -> Option<i64> {
        match node.props.get(name) {
            Some(Value::Int(n)) => Some(*n),
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Int(n) => Some(*n),
                _ => None,
            },
            _ => None,
        }
    }

    /// A yes-or-no prop, however the tree carries it: a `Bool`, an `Int` flag, or either
    /// wrapped in an option.
    fn flag_prop(node: &UiNode, name: &str) -> Option<bool> {
        let value = match node.props.get(name) {
            Some(Value::Opt(Some(held))) => &**held,
            Some(value) => value,
            None => return None,
        };
        match value {
            Value::Bool(flag) => Some(*flag),
            Value::Int(n) => Some(*n != 0),
            _ => None,
        }
    }

    fn book_details(tree: &UiNode) -> &UiNode {
        of_kind(tree, "ui.ModalDialog")
            .into_iter()
            .find(|node| text_prop(node, "title") == "Book details")
            .expect("the book details dialog")
    }

    fn prop(node: &UiNode, name: &str) -> String {
        match node.props.get(name) {
            Some(Value::Text(text)) => text.clone(),
            Some(Value::Float(n)) => n.to_string(),
            other => panic!("{name} of {} is {other:?}", node.kind),
        }
    }

    #[test]
    fn a_fresh_runtime_reads_each_readers_own_passage_and_finish_state() {
        let port = ResourceStore::in_memory().port();
        let device = Device::default();
        let start =
            |existing| Books::from_store(ResourceStore::new(port.clone()), &device, existing);
        let other = person("bea");
        let open_other = |books: &Books, book: &ResourceRef| {
            books
                .rt
                .open_view(
                    &other,
                    &books.app.view("book_page"),
                    vec![Value::resource(book)],
                )
                .unwrap()
        };
        let press = |view: &mut ViewInstance, label: &str| {
            let key = of_kind(view.tree(), "ui.Button")
                .into_iter()
                .find(|node| text_prop(node, "label") == label)
                .unwrap()
                .key
                .clone();
            view.press(&key).unwrap();
            view.poll_patches().unwrap();
        };
        let page = |view: &ViewInstance| of_kind(view.tree(), "ui.Reading")[0].key.clone();
        let end = |view: &mut ViewInstance| {
            view.fire_with(&page(view), "at_end", Some(&Value::Bool(true)))
                .unwrap();
            view.poll_patches().unwrap();
        };
        let check = |view: &ViewInstance, chapter: &str, character: i64| {
            assert_eq!(
                text_prop(of_kind(view.tree(), "ui.NavList")[0], "selected"),
                chapter
            );
            assert_eq!(
                of_kind(view.tree(), "ui.Reading")[0].props.get("resume"),
                Some(&Value::List(vec![Value::Int(1), Value::Int(character)]))
            );
        };
        let (lib, book) = {
            let books = start(None);
            let book = books.open();
            let mut mine = books.book_window(&book);
            settle_page(&mine, &page(&mine), [0, 0, 0, 1600, 0, 0, 1]);
            mine.poll_patches().unwrap();
            for chapter in [1, 2] {
                press(&mut mine, "Next");
                settle_page(&mine, &page(&mine), [1, 3, 12, 1600, chapter, 0, 1]);
                mine.poll_patches().unwrap();
            }
            end(&mut mine);
            press(&mut mine, "Mark finished");
            let mut peer = open_other(&books, &book);
            assert_eq!(
                text_prop(of_kind(peer.tree(), "ui.NavList")[0], "selected"),
                "0"
            );
            settle_page(&peer, &page(&peer), [1, 7, 16, 1600, 0, 0, 1]);
            peer.poll_patches().unwrap();
            (books.lib, book)
        };

        // Keep only the store port, file device and resource addresses between runtimes.
        for label in ["Mark as reading", "Mark finished"] {
            let books = start(Some(lib.clone()));
            assert_eq!(books.opened_books(), vec![book.clone()]);
            let progress = books.rt.project(&books.rt.read(&book, "progress").unwrap());
            let rows = progress["items"].as_array().unwrap();
            assert_eq!(rows.len(), 2);
            for (who, done) in [("me", label == "Mark as reading"), ("bea", false)] {
                let row = rows
                    .iter()
                    .find(|row| row["fields"]["who"]["actor"]["member"]["person"] == who)
                    .unwrap();
                assert_eq!(row["fields"]["finished"], done);
            }
            check(&open_other(&books, &book), "0", 7);
            let mut mine = books.book_window(&book);
            check(&mine, "2", 3);
            end(&mut mine);
            if label == "Mark as reading" {
                press(&mut mine, label);
            } else {
                assert!(
                    of_kind(mine.tree(), "ui.Button")
                        .into_iter()
                        .any(|node| text_prop(node, "label") == label)
                );
            }
        }
    }

    tilo_test_env::scenario! {
        fn a_book_opens_from_its_epub_and_is_read_a_chapter_at_a_time;

        phase opening_an_epub_gives_the_book_its_facts_and_chapters;
        {
            let books = Books::new();
            let book = books.open();
            assert_eq!(books.said(&book, "title"), "The Tide Glass");
            assert_eq!(books.said(&book, "author"), "Ada Ferrer");
            assert_eq!(books.said(&book, "subject"), "Fable");
            assert_eq!(books.said(&book, "language"), "en");
            assert_eq!(
                books.said(&book, "source"),
                format!("tilo-blob://{}", blake3::hash(&tideglass()).to_hex()),
                "the book is the file's content"
            );
            let window = books.book_window(&book);
            let contents: Vec<String> = of_kind(window.tree(), "ui.NavItem")
                .iter()
                .map(|item| text_prop(item, "label"))
                .collect();
            assert_eq!(
                contents,
                ["The Glass", "The Tide", "The Keepers"],
                "the contents are the package's spine, by its own labels"
            );
            let reading = of_kind(window.tree(), "ui.Reading");
            assert_eq!(reading.len(), 1, "the book's window holds one reading page");
            let next = of_kind(window.tree(), "ui.Button").into_iter()
                .find(|button| text_prop(button, "label") == "Next").unwrap();
            assert_eq!(text_prop(next, "description"), "The Tide",
                "a chapter turn announces where it leads");
            let opens = books
                .app
                .meta()
                .actions
                .iter()
                .find(|action| action.name == "open_book")
                .map(|action| action.opens.clone())
                .unwrap_or_default();
            assert!(
                opens.iter().any(|kind| kind == "application/epub+zip")
                    && opens.iter().any(|kind| kind == "epub"),
                "the app declares the EPUB files it opens: {opens:?}"
            );
        }

        phase the_same_file_opened_twice_is_one_book;
        {
            let books = Books::new();
            let first = books.open();
            let again = books.open();
            assert_eq!(
                (first.doc.clone(), &first.item),
                (again.doc.clone(), &again.item),
                "the file's content names one book"
            );
            assert_eq!(
                books.rt.project(&books.rt.read(&books.lib, "books").unwrap())["count"],
                serde_json::json!(1)
            );
        }

        phase a_watched_folder_gives_its_epubs_as_books;
        {
            let books = Books::new();
            books.device.put("books", "The Salt Road.epub", &saltroad());
            books.device.put("books", "notes.txt", b"salt on the road, and carts");
            books.call(
                "watch_folder",
                books.args(
                    "watch_folder",
                    &[("lib", Value::resource(&books.lib)), ("path", Value::text("books"))],
                ),
            );
            let shelf = books.rt.project(&books.rt.read(&books.lib, "books").unwrap());
            assert_eq!(
                shelf["count"],
                serde_json::json!(1),
                "the folder's EPUB becomes a book, and its text file is no book"
            );
            let folders = books.rt.project(&books.rt.read(&books.lib, "folders").unwrap());
            assert_eq!(folders["count"], serde_json::json!(1));
            let watches = books.device.watches();
            assert!(!watches.is_empty(), "the platform keeps the watch");
            assert!(
                watches
                    .iter()
                    .all(|(path, run)| path == "books" && run == "foldered"),
                "the watch names the folder and the library's scan: {watches:?}"
            );
            // A book arrives in the folder: the platform runs the watched action.
            books.device.put("books", "The Tide Glass.epub", &tideglass());
            books.call(
                "foldered",
                books.args("foldered", &[("lib", Value::resource(&books.lib))]),
            );
            let shelf = books.rt.project(&books.rt.read(&books.lib, "books").unwrap());
            assert_eq!(
                shelf["count"],
                serde_json::json!(2),
                "what arrived is a book too, and the one already read is not read again"
            );
        }

        phase a_failed_read_is_retried_from_settings_without_reimporting_the_other_books;
        {
            let books = Books::new();
            let device = &books.device;
            device.put("books", "salt.epub", &saltroad());
            device.put("books", "tide.EPUB", &tideglass());
            *device.unreadable.borrow_mut() = Some("books/tide.EPUB".into());
            let mut window = books.window("library", vec![Value::resource(&books.lib)]);
            let press = |window: &mut ViewInstance, label: &str| {
                let key = of_kind(window.tree(), "ui.Button").into_iter()
                    .find(|node| text_prop(node, "label") == label).unwrap().key.clone();
                window.press(&key).unwrap();
                window.poll_patches().unwrap();
            };
            press(&mut window, "Settings");
            device.files.pick_folder("books");
            press(&mut window, "Watch a folder…");
            let count = || books.rt.project(&books.rt.read(&books.lib, "books").unwrap())["count"].clone();
            assert_eq!(count(), 1);
            *device.unreadable.borrow_mut() = Some("books/salt.epub".into());
            press(&mut window, "Retry");
            assert_eq!(count(), 2);
            device.disk.borrow_mut().remove("books");
            press(&mut window, "Scan folder");
            device.put("books", "notes.txt", b"");
            press(&mut window, "Retry");
            assert_eq!(count(), 2);
            assert!(of_kind(window.tree(), "ui.Button").iter()
                .any(|node| text_prop(node, "label") == "Scan folder"));
        }

        phase the_picker_adds_a_batch_to_the_current_collection_including_an_existing_book;
        {
            let books = Books::new();
            let book = books.open();
            books.call("show_passage", books.args("show_passage", &[
                ("b", Value::resource(&book)), ("chapter", Value::Int(1)), ("block", Value::Int(2)),
            ]));
            books.call("new_collection", books.args("new_collection", &[
                ("lib", Value::resource(&books.lib)), ("name", Value::text("Island stories")),
            ]));
            let mut window = books.window("library", vec![Value::resource(&books.lib)]);
            let group = of_kind(window.tree(), "ui.NavItem").into_iter()
                .find(|node| text_prop(node, "label") == "Island stories").unwrap();
            let id = text_prop(group, "key");
            let list = of_kind(window.tree(), "ui.NavList")[0].key.clone();
            window.fire_with(&list, "select", Some(&Value::text(id))).unwrap();
            window.poll_patches().unwrap();
            let add = of_kind(window.tree(), "ui.Button").into_iter()
                .find(|node| text_prop(node, "label") == "Import into collection").unwrap().key.clone();
            let files = &books.device.files;
            files.pick(vec![]);
            window.press(&add).unwrap();
            assert!(files.asked().last().unwrap().multiple);
            files.refusing_chooser(Some("No access"));
            assert!(window.press(&add).unwrap_err().to_string().contains("No access"));
            files.refusing_chooser(None);
            window.poll_patches().unwrap();
            assert!(of_kind(window.tree(), "ui.MediaCard").is_empty());
            files.pick(vec![
                files.keeping("The Tide Glass.epub", "application/epub+zip", &tideglass()),
                files.keeping("Salt.EPUB", "application/octet-stream", &saltroad()),
            ]);
            for _ in 0..2 {
                window.press(&add).unwrap();
                window.poll_patches().unwrap();
                assert_eq!(of_kind(window.tree(), "ui.MediaCard").len(), 2);
                assert_eq!(books.rt.project(&books.rt.read(&books.lib, "books").unwrap())["count"], 2);
                assert_eq!(books.progress(&book, "block"), 2);
            }
        }

        phase a_chapter_is_opened_from_the_contents;
        {
            let books = Books::new();
            let book = books.open();
            let second = {
                let contents = books.book_window(&book);
                let ids: Vec<String> = of_kind(contents.tree(), "ui.NavItem")
                    .iter()
                    .map(|node| node.key.clone())
                    .collect();
                ids
            };
            assert_eq!(second.len(), 3);
            books.call(
                "show_passage",
                books.args(
                    "show_passage",
                    &[
                        ("b", Value::resource(&book)),
                        ("chapter", Value::Int(1)),
                        ("block", Value::Int(2)),
                    ],
                ),
            );
            assert_eq!(books.progress(&book, "chapter"), serde_json::json!(1));
            assert_eq!(
                books.progress(&book, "block"),
                serde_json::json!(2),
                "the link keeps the block it asks for"
            );
        }

        phase a_book_is_dropped_on_the_shelf_and_a_photo_is_not;
        {
            let books = Books::new();
            let book = Value::file(books.device.files.keeping("The Tide Glass.epub", "application/epub+zip", &tideglass()));
            let picture = Value::file(books.device.files.keeping("cover.png", "image/png", b"png"));
            books.call(
                "drop_books",
                books.args(
                    "drop_books",
                    &[("lib", Value::resource(&books.lib)), ("files", Value::List(vec![book.clone(), picture]))],
                ),
            );
            assert_eq!(
                books.rt.project(&books.rt.read(&books.lib, "books").unwrap())["count"],
                serde_json::json!(1),
                "the EPUB is added and the picture is not"
            );
            let original = books.opened_books().pop().unwrap();
            books.call("archive_books", books.args("archive_books", &[
                ("books", Value::List(vec![Value::resource(&original)])),
                ("archive", Value::Bool(true)),
            ]));
            assert!(books.opened_books().is_empty());
            books.call("drop_books", books.args("drop_books", &[
                ("lib", Value::resource(&books.lib)), ("files", Value::List(vec![book])),
            ]));
            assert_eq!(books.opened_books(), vec![original], "re-adding restores the same book");
        }

        phase a_passage_is_highlighted_with_its_words;
        {
            let books = Books::new();
            let book = books.open();
            books.call(
                "highlight",
                books.args(
                    "highlight",
                    &[
                        ("b", Value::resource(&book)),
                        ("chapter", Value::Int(0)),
                        (
                            "ranges",
                            Value::List(vec![Value::Int(1), Value::Int(0), Value::Int(10)]),
                        ),
                        ("color", Value::text("#f5d76e")),
                    ],
                ),
            );
            let marks = books.rt.project(&books.rt.read(&book, "marks").unwrap());
            assert_eq!(marks["count"], serde_json::json!(1));
            let window = books.book_window(&book);
            let reading = of_kind(window.tree(), "ui.Reading")[0];
            let highlights = match reading.props.get("highlights") {
                Some(Value::List(items)) => items
                    .iter()
                    .map(|item| match item {
                        Value::Text(text) => text.clone(),
                        other => panic!("a highlight is text, not {other:?}"),
                    })
                    .collect::<Vec<_>>(),
                other => panic!("highlights read {other:?}"),
            };
            assert_eq!(
                highlights,
                ["1:0:10:#f5d76e"],
                "the page bands the passage the mark anchors"
            );
        }

        phase a_passage_across_blocks_is_one_mark;
        {
            let books = Books::new();
            let book = books.open();
            books.call(
                "highlight",
                books.args(
                    "highlight",
                    &[
                        ("b", Value::resource(&book)),
                        ("chapter", Value::Int(0)),
                        (
                            "ranges",
                            Value::List(vec![
                                Value::Int(1),
                                Value::Int(0),
                                Value::Int(10),
                                Value::Int(2),
                                Value::Int(0),
                                Value::Int(5),
                            ]),
                        ),
                        ("color", Value::text("#f5d76e")),
                    ],
                ),
            );
            assert_eq!(
                books.rt.project(&books.rt.read(&book, "marks").unwrap())["count"],
                serde_json::json!(1),
                "a passage crossing blocks is one mark"
            );
            let excerpt = books.mark_field(&book, "excerpt");
            assert!(
                excerpt
                    .as_str()
                    .is_some_and(|words| words.contains(" … ")),
                "its words name both blocks: {excerpt}"
            );
            let window = books.book_window(&book);
            let reading = of_kind(window.tree(), "ui.Reading")[0];
            match reading.props.get("highlights") {
                Some(Value::List(items)) => assert_eq!(items.len(), 2, "a band for each block"),
                other => panic!("highlights read {other:?}"),
            }
        }

        phase a_note_and_a_comment_stand_on_their_passages;
        {
            let books = Books::new();
            let book = books.open();
            books.call(
                "highlight",
                books.args(
                    "highlight",
                    &[
                        ("b", Value::resource(&book)),
                        ("chapter", Value::Int(0)),
                        (
                            "ranges",
                            Value::List(vec![Value::Int(1), Value::Int(0), Value::Int(6)]),
                        ),
                        ("color", Value::text("#f5d76e")),
                    ],
                ),
            );
            books.call(
                "add_note",
                books.args(
                    "add_note",
                    &[
                        ("b", Value::resource(&book)),
                        ("chapter", Value::Int(0)),
                        (
                            "ranges",
                            Value::List(vec![Value::Int(1), Value::Int(0), Value::Int(6)]),
                        ),
                        ("color", Value::text("#f5d76e")),
                        ("text", Value::Rich(tilolang_runtime::rich::RichValue::from_text("A note of mine"))),
                    ],
                ),
            );
            assert_eq!(
                books.rt.project(&books.rt.read(&book, "marks").unwrap())["count"],
                serde_json::json!(2)
            );
        }

        phase a_highlight_keeps_its_thread_when_its_author_adds_a_note;
        {
            let books = Books::new();
            let book = books.open();
            let rich = |s: &str| Value::Rich(tilolang_runtime::rich::RichValue::from_text(s));
            books.call("highlight", books.args("highlight", &[
                ("b", Value::resource(&book)),
                ("chapter", Value::Int(0)),
                ("ranges", Value::List(vec![Value::Int(1), Value::Int(4), Value::Int(14)])),
                ("color", Value::text("#f5d76e")),
            ]));
            let mark = books.mark_of(&book);
            let args = |action: &str, words: &str| books.args(action, &[
                ("b", Value::resource(&book)),
                ("m", Value::resource(&mark)),
                ("text", rich(words)),
            ]);
            books.call("comment", args("comment", "Look at the tide"));
            let edit = books.app.action("edit_mark_text");
            assert!(books.rt.invoke_action(&person("other"),
                (edit.as_str(), args("edit_mark_text", "Not mine"))).is_err());
            let mut reader = books.book_window(&book);
            let annotations = of_kind(reader.tree(), "ui.Button").into_iter()
                .find(|node| text_prop(node, "label") == "Annotations").unwrap().key.clone();
            reader.press(&annotations).unwrap();
            reader.poll_patches().unwrap();
            let choose = |window: &mut ViewInstance, label: &str| {
                let key = of_kind(window.tree(), "ui.MenuItem").into_iter()
                    .find(|item| text_prop(item, "label") == label).unwrap().key.clone();
                window.fire(&key, "choose").unwrap();
                window.poll_patches().unwrap();
            };
            let dialog = |window: &ViewInstance, title: &str| {
                of_kind(window.tree(), "ui.ModalDialog").into_iter()
                    .find(|node| text_prop(node, "title") == title).unwrap().clone()
            };
            let write = |window: &mut ViewInstance, title: &str, words: &str| {
                let editor = dialog(window, title);
                let field = of_kind(&editor, "ui.RichInput")[0].key.clone();
                window.edit(&field, &rich(words)).unwrap();
                window.poll_patches().unwrap();
            };
            choose(&mut reader, "Add note");
            write(&mut reader, "Add note", "  ");
            assert_eq!(flag_prop(&dialog(&reader, "Add note"), "primary_enabled"), Some(false));
            write(&mut reader, "Add note", "First clue");
            let save = dialog(&reader, "Add note").key;
            reader.fire(&save, "act_primary").unwrap();
            reader.poll_patches().unwrap();
            assert_eq!(books.said(&mark, "kind"), "note");
            assert_eq!(books.said(&mark, "color"), "#f5d76e");
            assert_eq!(books.mark_field(&book, "start"), serde_json::json!(4));
            choose(&mut reader, "Edit comment");
            write(&mut reader, "Edit comment", "Watch the tide");
            let save = dialog(&reader, "Edit comment").key;
            reader.fire(&save, "act_primary").unwrap();
            reader.poll_patches().unwrap();
            choose(&mut reader, "Copy comment");
            assert_eq!(books.device.clip.text(), "Watch the tide");
            choose(&mut reader, "Edit note");
            write(&mut reader, "Edit note", "My draft");
            let stale = args("edit_mark_text", "From my other device");
            books.call("edit_mark_text", stale);
            reader.poll_patches().unwrap();
            let editor = dialog(&reader, "Edit note");
            assert_eq!(flag_prop(&editor, "primary_enabled"), Some(false));
            let copy = of_kind(&editor, "ui.Button").into_iter()
                .find(|node| text_prop(node, "label") == "Copy draft").unwrap().key.clone();
            reader.press(&copy).unwrap();
            assert_eq!(books.device.clip.text(), "My draft");
            assert_eq!(books.mark_field(&book, "text"), serde_json::json!("From my other device"));
            reader.fire(&editor.key, "act_secondary").unwrap();
            reader.poll_patches().unwrap();
            let list = dialog(&reader, "Annotations");
            assert_eq!(of_kind(&list, "ui.ListRow").len(), 1);
            let row = of_kind(&list, "ui.ListRow")[0].key.clone();
            reader.fire(&row, "activate").unwrap();
            reader.poll_patches().unwrap();
            let page = of_kind(reader.tree(), "ui.Reading")[0];
            assert_eq!(number_prop(page, "reveal_character"), Some(4));
        }

        phase two_bookmarks_in_one_paragraph_return_to_their_own_words;
        {
            let books = Books::new();
            let book = books.open();
            let toggle = |character| {
                books.call(
                    "toggle_bookmark",
                    books.args(
                        "toggle_bookmark",
                        &[
                            ("b", Value::resource(&book)),
                            ("chapter", Value::Int(0)),
                            ("block", Value::Int(1)),
                            ("character", Value::Int(character)),
                        ],
                    ),
                )
            };
            toggle(4);
            toggle(0);
            let mut window = books.book_window(&book);
            let annotations = of_kind(window.tree(), "ui.Button").into_iter()
                .find(|node| text_prop(node, "label") == "Annotations").unwrap().key.clone();
            window.press(&annotations).unwrap();
            window.poll_patches().unwrap();
            let dialog = of_kind(window.tree(), "ui.ModalDialog").into_iter()
                .find(|node| text_prop(node, "title") == "Annotations").unwrap();
            let rows = of_kind(dialog, "ui.ListRow");
            assert!(text_prop(rows[0], "title").starts_with("The tide glass"));
            let excerpt = text_prop(rows[1], "title");
            assert!(excerpt.starts_with("tide glass stood"));
            let row = rows[1].key.clone();
            let context = of_kind(dialog, "ui.ContextMenu")[1];
            let copy = of_kind(context, "ui.MenuItem").into_iter()
                .find(|item| text_prop(item, "label") == "Copy passage").unwrap().key.clone();
            window.fire(&copy, "choose").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(books.device.clip.text(), excerpt);
            window.fire_with(&row, "activate", None).unwrap();
            window.poll_patches().unwrap();
            let reading = of_kind(window.tree(), "ui.Reading")[0];
            assert_eq!(number_prop(reading, "reveal"), Some(1));
            assert_eq!(number_prop(reading, "reveal_character"), Some(4));
            assert_eq!(flag_prop(reading, "bookmarked"), Some(true));
            let reopened = books.book_window(&book);
            let page = of_kind(reopened.tree(), "ui.Reading")[0];
            assert_eq!(page.props.get("resume"), Some(&Value::List(vec![Value::Int(1), Value::Int(4)])));
            toggle(4);
            assert_eq!(books.rt.project(&books.rt.read(&book, "marks").unwrap())["count"], serde_json::json!(1));
            assert_eq!(books.mark_field(&book, "start"), serde_json::json!(0));
        }

        phase finishing_and_resuming_on_the_last_page_keeps_the_passage;
        {
            let books = Books::new();
            let book = books.open();
            books.call("show_passage", books.args("show_passage", &[
                ("b", Value::resource(&book)), ("chapter", Value::Int(2)),
                ("block", Value::Int(1)), ("character", Value::Int(3)),
            ]));
            let mut reader = books.book_window(&book);
            let surface = of_kind(reader.tree(), "ui.Reading")[0].key.clone();
            reader.fire_with(&surface, "at_end", Some(&Value::Bool(true))).unwrap();
            reader.poll_patches().unwrap();
            for (label, finished) in [("Mark finished", true), ("Mark as reading", false)] {
                let key = of_kind(reader.tree(), "ui.Button").into_iter()
                    .find(|node| text_prop(node, "label") == label).unwrap().key.clone();
                reader.press(&key).unwrap();
                reader.poll_patches().unwrap();
                assert_eq!(books.progress(&book, "finished"), serde_json::json!(finished), "{label}");
                assert_eq!(books.progress(&book, "character"), serde_json::json!(3));
            }
        }

        phase a_scroll_to_the_end_can_be_reversed_without_finishing_the_book;
        {
            let books = Books::new();
            let book = books.open();
            books.call("set_reading_mode", books.args("set_reading_mode", &[
                ("lib", Value::resource(&books.lib)), ("mode", Value::text("continuous")),
            ]));
            books.call("show_passage", books.args("show_passage", &[
                ("b", Value::resource(&book)), ("chapter", Value::Int(2)),
                ("block", Value::Int(1)), ("character", Value::Int(3)),
            ]));
            let mut reader = books.book_window(&book);
            let surface = of_kind(reader.tree(), "ui.Reading")[0].key.clone();
            let button = |view: &ViewInstance, label: &str| of_kind(view.tree(), "ui.Button")
                .into_iter().find(|node| text_prop(node, "label") == label)
                .map(|node| node.key.clone());
            reader.fire_with(&surface, "at_end", Some(&Value::Bool(false))).unwrap();
            reader.poll_patches().unwrap();
            assert!(button(&reader, "Mark finished").is_none());
            reader.press(&button(&reader, "Go to end").unwrap()).unwrap();
            reader.poll_patches().unwrap();
            assert_eq!(books.progress(&book, "place"), serde_json::json!(1.0));
            reader.fire_with(&surface, "at_end", Some(&Value::Bool(true))).unwrap();
            reader.poll_patches().unwrap();
            assert!(button(&reader, "Mark finished").is_some());
            assert!(button(&reader, "Go to end").is_none());
            assert_eq!(books.progress(&book, "finished"), serde_json::json!(false));
            reader.press(&button(&reader, "Return to passage").unwrap()).unwrap();
            reader.poll_patches().unwrap();
            reader.fire_with(&surface, "at_end", Some(&Value::Bool(false))).unwrap();
            reader.poll_patches().unwrap();
            assert!(button(&reader, "Mark finished").is_none());
            assert_eq!(books.progress(&book, "block"), serde_json::json!(1));
            assert_eq!(books.progress(&book, "character"), serde_json::json!(3));
        }

        phase the_passage_drives_progress_on_the_shelf_and_after_reflow;
        {
            let books = Books::new();
            let book = books.open();
            let mut reader = books.book_window(&book);
            let page = of_kind(reader.tree(), "ui.Reading")[0].key.clone();
            let progress = |view: &ViewInstance| {
                let bar = of_kind(view.tree(), "ui.ProgressBar")[0];
                prop(bar, "value").parse::<f64>().unwrap()
            };
            // The first page may be the entire chapter. Merely opening it has
            // not moved past a single word.
            reader.fire_with(&page, "pages", Some(&Value::Int(1))).unwrap();
            reader.poll_patches().unwrap();
            assert!(progress(&reader).abs() < 1e-6);
            settle_page(&reader, &page, [7, 12, 800, 1600, 0, 0, 1]);
            reader.poll_patches().unwrap();
            let reached = progress(&reader);
            assert!(reached > 0.1 && reached < 0.25, "halfway through the first chapter: {reached}");
            for count in [21, 4, 1] {
                reader.fire_with(&page, "pages", Some(&Value::Int(count))).unwrap();
                reader.poll_patches().unwrap();
                assert!((progress(&reader) - reached).abs() < 1e-6);
            }
            books.call("set_reading_mode", books.args("set_reading_mode", &[
                ("lib", Value::resource(&books.lib)), ("mode", Value::text("continuous")),
            ]));
            reader.poll_patches().unwrap();
            assert!((progress(&reader) - reached).abs() < 1e-6);
            let reopened = books.book_window(&book);
            assert!((progress(&reopened) - reached).abs() < 1e-6);
            let shelf = books.window("library", vec![Value::resource(&books.lib)]);
            let card = of_kind(shelf.tree(), "ui.MediaCard")[0];
            assert_eq!(card.props.get("progress"), Some(&Value::Float(reached)));
        }

        phase previewing_a_destination_keeps_the_saved_words_until_the_reader_jumps;
        {
            let books = Books::new();
            let book = books.open();
            let mut window = books.book_window(&book);
            let reading = of_kind(window.tree(), "ui.Reading")[0].key.clone();
            window.fire_with(&reading, "pages", Some(&Value::Int(12))).unwrap();
            window.poll_patches().unwrap();
            settle_page(&window, &reading, [0, 4, 4, 600, 0, 0, 12]);
            window.poll_patches().unwrap();
            let open_location = |window: &mut ViewInstance| {
                let button = of_kind(window.tree(), "ui.Button").into_iter()
                    .find(|node| node.props.get("description").and_then(Value::as_text) == Some("Go to location"))
                    .expect("the page indicator opens navigation").key.clone();
                window.press(&button).unwrap();
                window.poll_patches().unwrap();
                let dialog = of_kind(window.tree(), "ui.ModalDialog").into_iter()
                    .find(|node| text_prop(node, "title") == "Go to location").unwrap();
                assert_eq!(flag_prop(dialog, "open"), Some(true));
                dialog.key.clone()
            };
            let preview = |window: &mut ViewInstance, label: &str, value: f64| {
                let key = open_location(window);
                let dialog = of_kind(window.tree(), "ui.ModalDialog").into_iter()
                    .find(|node| node.key == key).unwrap();
                let sliders = of_kind(dialog, "ui.Slider");
                assert_eq!(sliders.len(), 1);
                assert_eq!(text_prop(sliders[0], "label"), label);
                let slider = sliders[0].key.clone();
                window.fire_with(&slider, "change", Some(&Value::Float(value))).unwrap();
                window.poll_patches().unwrap();
                key
            };
            let dialog = preview(&mut window, "Page in chapter", 9.0);
            let destination = of_kind(window.tree(), "ui.ModalDialog").into_iter()
                .find(|node| node.key == dialog).unwrap();
            assert!(of_kind(destination, "ui.Text").iter().any(|label| {
                let value = text_prop(label, "value");
                value.strip_prefix('≈').and_then(|v| v.strip_suffix("% of book"))
                    .and_then(|v| v.parse::<u32>().ok()).is_some_and(|p| (20..30).contains(&p))
            }), "the preview counts the book, not just this chapter");
            assert_eq!(number_prop(of_kind(window.tree(), "ui.Reading")[0], "preview_at"), Some(8));
            // A measurement for a page the slider already passed can arrive late.
            let shows_destination = |window: &ViewInstance| {
                let sheet = of_kind(window.tree(), "ui.ModalDialog").into_iter()
                    .find(|node| node.key == dialog).unwrap();
                text_prop(of_kind(sheet, "ui.Reading")[0], "sample").starts_with("found it on the shingle")
            };
            for (page, visible) in [(7, false), (8, true)] {
                let measured = Value::List([2, 8, 145, 600, page, 0].map(Value::Int).into());
                window.fire_with(&reading, "previewed", Some(&measured)).unwrap();
                window.poll_patches().unwrap();
                assert_eq!(shows_destination(&window), visible);
            }
            // Once the right excerpt is showing, neither an earlier page nor
            // another chapter arriving out of order can displace it.
            for (page, chapter) in [(7, 0), (8, 1)] {
                let late = Value::List([0, 0, 0, 600, page, chapter].map(Value::Int).into());
                window.fire_with(&reading, "previewed", Some(&late)).unwrap();
                window.poll_patches().unwrap();
                assert!(shows_destination(&window));
            }
            assert_eq!(books.progress(&book, "page"), serde_json::json!(0));
            window.fire(&dialog, "act_secondary").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(books.progress(&book, "character"), serde_json::json!(4));

            let return_button = |window: &ViewInstance| of_kind(window.tree(), "ui.Button").into_iter()
                .find(|button| text_prop(button, "label") == "Return to passage")
                .map(|button| button.key.clone());
            assert!(return_button(&window).is_none(), "cancelling never starts a detour");
            // Reading elsewhere in another window must not move this window's return point.
            let other = books.rt.open_window(
                &me(), "other copy", &books.app.view("book_page"), vec![Value::resource(&book)],
            ).unwrap();
            let other_page = of_kind(other.tree(), "ui.Reading")[0].key.clone();
            let later = Value::List(vec![Value::Int(1), Value::Int(9)]);
            settle_page(&other, &other_page, [1, 9, 54, 600, 0, 1, 12]);
            window.poll_patches().unwrap();
            assert_eq!(books.progress(&book, "character"), serde_json::json!(9));

            let dialog = preview(&mut window, "Page in chapter", 12.0);
            window.fire(&dialog, "act_primary").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(books.progress(&book, "page"), serde_json::json!(11));
            assert_eq!(books.progress(&book, "character"), serde_json::json!(-1));
            window.fire_with(&reading, "showing", Some(&later)).unwrap();
            window.poll_patches().unwrap();
            let dialog = open_location(&mut window);
            let sheet = of_kind(window.tree(), "ui.ModalDialog").into_iter()
                .find(|node| node.key == dialog).unwrap();
            let first = of_kind(sheet, "ui.Reading")[0];
            let excerpt = first.key.clone();
            let held = text_prop(first, "sample");
            let Some(Value::List(ahead)) = first.props.get("sample_after") else {
                panic!("missing adjacent chapter")
            };
            let ahead = ahead.clone();
            assert_eq!(number_prop(first, "section_count"), Some(3));
            window.fire_with(&excerpt, "boundary", Some(&Value::Int(1))).unwrap();
            window.poll_patches().unwrap();
            let destination = of_kind(window.tree(), "ui.ModalDialog").into_iter()
                .find(|node| node.key == dialog).unwrap();
            let second = of_kind(destination, "ui.Reading")[0];
            assert_eq!(ahead, [Value::text("The Tide"), Value::text(text_prop(second, "sample"))],
                "the passage revealed during the drag is the one that settles");
            assert_eq!(second.props.get("sample_before"),
                Some(&Value::List(vec![Value::text("The Glass"), Value::text(held)])),
                "swiping back reveals the passage we left, not the chapter opening");
            assert!(text_prop(second, "sample")
                .starts_with("The tide came in under the fog"),
                "recognise the destination by its opening words beyond the heading");
            assert_eq!(books.progress(&book, "chapter"), serde_json::json!(0));
            window.fire(&dialog, "act_primary").unwrap();
            window.poll_patches().unwrap();
            let reopened = books.rt.open_window(
                &me(), "second reader", &books.app.view("book_page"), vec![Value::resource(&book)],
            ).unwrap();
            let page = of_kind(reopened.tree(), "ui.Reading")[0];
            assert_eq!(number_prop(page, "section"), Some(1));
            assert_eq!(number_prop(page, "page"), Some(0));

            books.call("set_reading_mode", books.args("set_reading_mode", &[
                ("lib", Value::resource(&books.lib)), ("mode", Value::text("continuous")),
            ]));
            window.poll_patches().unwrap();
            let dialog = preview(&mut window, "Position in chapter", 75.0);
            assert_eq!(number_prop(of_kind(window.tree(), "ui.Reading")[0], "preview_at"), Some(75));
            window.fire(&dialog, "act_primary").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(books.progress(&book, "place"), serde_json::json!(0.75));

            assert!(return_button(&reopened).is_none(), "a second window has its own place");
            let back = return_button(&window).expect("return after changing chapters and layout");
            window.press(&back).unwrap();
            window.poll_patches().unwrap();
            let page = of_kind(window.tree(), "ui.Reading")[0];
            assert_eq!(number_prop(page, "section"), Some(0));
            assert_eq!(number_prop(page, "reveal"), Some(0));
            assert_eq!(number_prop(page, "reveal_character"), Some(4));
            assert!(return_button(&window).is_none());
            let reopened = books.book_window(&book);
            let words = Value::List(vec![Value::Int(0), Value::Int(4)]);
            assert_eq!(of_kind(reopened.tree(), "ui.Reading")[0].props.get("resume"), Some(&words));
        }

        phase a_pages_bookmark_goes_on_and_off;
        {
            let books = Books::new();
            let book = books.open();
            let toggle = || {
                books.call(
                    "toggle_bookmark",
                    books.args(
                        "toggle_bookmark",
                        &[
                            ("b", Value::resource(&book)),
                            ("chapter", Value::Int(0)),
                            ("block", Value::Int(0)),
                        ],
                    ),
                )
            };
            toggle();
            assert_eq!(
                books.rt.project(&books.rt.read(&book, "marks").unwrap())["count"],
                serde_json::json!(1)
            );
            toggle();
            assert_eq!(
                books.rt.project(&books.rt.read(&book, "marks").unwrap())["count"],
                serde_json::json!(0),
                "pressing it again takes the bookmark off"
            );
        }

        phase a_palette_is_chosen_and_one_of_the_readers_own_made_and_deleted;
        {
            let books = Books::new();
            assert_eq!(books.said(&books.lib, "scheme"), "Sepia");
            books.call(
                "set_scheme",
                books.args("set_scheme", &[("lib", Value::resource(&books.lib)), ("name", Value::text("Dark"))]),
            );
            let book = books.open();
            let paper = || prop(of_kind(books.book_window(&book).tree(), "ui.Reading")[0], "paper");
            assert_eq!(paper(), "#141417", "older Dark choices still show Night");
            books.call(
                "add_scheme",
                books.args(
                    "add_scheme",
                    &[
                        ("lib", Value::resource(&books.lib)),
                        ("name", Value::text("Mine")),
                        ("page", Value::text("#102030")),
                        ("ink", Value::text("#ffffff")),
                    ],
                ),
            );
            // The settings' button makes the palette and chooses it; the action that makes
            // one only adds it to the reader's own.
            books.call(
                "set_scheme",
                books.args("set_scheme", &[("lib", Value::resource(&books.lib)), ("name", Value::text("Mine"))]),
            );
            assert_eq!(paper(), "#102030");
            let window = books.window("library_settings", vec![Value::resource(&books.lib)]);
            assert!(
                of_kind(window.tree(), "ui.ListRow")
                    .iter()
                    .any(|row| row.props.get("title") == Some(&Value::text("Mine"))),
                "the reader's own palette stands in the settings"
            );
            let mut window = books.window("library", vec![Value::resource(&books.lib)]);
            let settings = of_kind(window.tree(), "ui.Button")
                .into_iter()
                .find(|node| text_prop(node, "label") == "Settings")
                .expect("the library offers its settings")
                .key.clone();
            window.press(&settings).unwrap();
            window.poll_patches().unwrap();
            assert!(of_kind(window.tree(), "ui.ListRow").iter()
                .any(|row| row.props.get("title") == Some(&Value::text("Mine"))),
                "opening Settings from the library reaches the saved palette");
        }

        phase two_open_readers_share_palettes_and_keep_their_own_layout;
        {
            let books = Books::new();
            let book = books.open();
            let peer = agent("scribe");
            let lib = Value::resource(&books.lib);
            let mut other = books.rt.open_view(&peer, &books.app.view("book_page"),
                vec![Value::resource(&book)]).unwrap();
            let mut mine = books.book_window(&book);
            let page = |w: &ViewInstance| of_kind(w.tree(), "ui.Reading")[0].clone();
            let before = page(&other);
            books.call("create_palette", books.args("create_palette", &[
                ("lib", lib.clone()), ("name", Value::text("  Moon  ")),
                ("paper", Value::text("#102030")), ("ink", Value::text("#ffffff")),
            ]));
            books.call("animate_pages", books.args("animate_pages", &[
                ("lib", lib.clone()), ("on", Value::Bool(false)),
            ]));
            books.call("set_reading_mode", books.args("set_reading_mode", &[
                ("lib", lib.clone()), ("mode", Value::text("continuous")),
            ]));
            mine.poll_patches().unwrap();
            other.poll_patches().unwrap();
            assert_eq!(prop(&page(&mine), "paper"), "#102030");
            assert_eq!(prop(&page(&mine), "mode"), "continuous");
            assert_eq!(flag_prop(&page(&mine), "animate_turns"), Some(false));
            for key in ["paper", "ink", "mode", "animate_turns"] {
                assert_eq!(page(&other).props.get(key), before.props.get(key), "{key} is personal");
            }
            books.call_as(&peer, "set_scheme", books.args("set_scheme", &[
                ("lib", lib.clone()), ("name", Value::text("Moon")),
            ]));
            let settings = books.window("library_settings", vec![lib]);
            let reset = of_kind(settings.tree(), "ui.Button").into_iter()
                .find(|node| text_prop(node, "label") == "Reset reading settings").unwrap().key.clone();
            settings.press(&reset).unwrap();
            mine.poll_patches().unwrap();
            other.poll_patches().unwrap();
            assert_eq!(prop(&page(&other), "paper"), "#102030", "the other reader kept Moon");
            for key in ["paper", "ink", "mode", "animate_turns"] {
                assert_eq!(page(&mine).props.get(key), before.props.get(key), "restored {key}");
            }
            assert_eq!(prop(&page(&books.book_window(&book)), "paper"), "#f5ead6");
        }

        phase a_palette_is_previewed_before_it_is_saved;
        {
            let books = Books::new();
            let mut settings = books.window("library_settings", vec![Value::resource(&books.lib)]);
            let add = of_kind(settings.tree(), "ui.Button").into_iter()
                .find(|node| text_prop(node, "label") == "New palette").unwrap().key.clone();
            settings.press(&add).unwrap();
            settings.poll_patches().unwrap();
            let sheet = of_kind(settings.tree(), "ui.ModalDialog")[0];
            let key = sheet.key.clone();
            let name = of_kind(sheet, "ui.TextInput")[0].key.clone();
            let picker = of_kind(sheet, "ui.ColorPicker")[0].key.clone();
            settings.edit(&name, &Value::text("  night ")).unwrap();
            settings.edit(&picker, &Value::text("#aceace")).unwrap();
            settings.poll_patches().unwrap();
            let sheet = of_kind(settings.tree(), "ui.ModalDialog")[0];
            assert_eq!(flag_prop(sheet, "primary_enabled"), Some(false));
            assert_eq!(prop(of_kind(sheet, "ui.Reading")[0], "paper"), "#aceace");
            assert_eq!(prop(of_kind(settings.tree(), "ui.Reading")[0], "paper"), "#f5ead6");
            settings.fire(&key, "act_secondary").unwrap();
            settings.poll_patches().unwrap();
            assert!(of_kind(settings.tree(), "ui.ModalDialog").is_empty());
            assert_eq!(prop(of_kind(settings.tree(), "ui.Reading")[0], "paper"), "#f5ead6");
        }

        phase the_faces_the_device_has_are_offered;
        {
            let books = Books::new();
            let lib = Value::resource(&books.lib);
            // The reader starts with the faces the toolkit ships, and the plain three.
            let settings = books.window("library_settings", vec![lib.clone()]);
            let titles: Vec<String> = of_kind(settings.tree(), "ui.ListRow")
                .into_iter()
                .map(|row| text_prop(row, "title"))
                .collect();
            for face in [
                "Serif",
                "Sans",
                "Monospace",
                "Libertinus",
                "Literata",
                "EB Garamond",
                "Source Serif",
            ] {
                assert!(
                    titles.iter().any(|title| title == face),
                    "the reader ships with {face}: {titles:?}"
                );
            }
            // A family this device sets text in is added, then renamed.
            books.call(
                "add_font",
                books.args("add_font", &[("lib", lib.clone()), ("family", Value::text("Our Sans"))]),
            );
            let added = books.face("Our Sans");
            books.call(
                "rename_font",
                books.args(
                    "rename_font",
                    &[
                        ("lib", lib.clone()),
                        ("f", Value::resource(&added)),
                        ("name", Value::text("Our own sans")),
                    ],
                ),
            );
            let settings = books.window("library_settings", vec![lib.clone()]);
            assert!(
                of_kind(settings.tree(), "ui.ListRow")
                    .iter()
                    .any(|row| text_prop(row, "title") == "Our own sans"),
                "the settings call the face the name a person gave it"
            );
            // The face is chosen, reads larger by its own size, and hides from the reader's
            // quick picker while the settings still offer it.
            books.call(
                "set_face",
                books.args("set_face", &[("lib", lib.clone()), ("face", Value::text("Our Sans"))]),
            );
            books.call(
                "set_font_size",
                books.args(
                    "set_font_size",
                    &[
                        ("lib", lib.clone()),
                        ("f", Value::resource(&added)),
                        ("size", Value::Float(1.4)),
                    ],
                ),
            );
            let book = books.open();
            let page = books.book_window(&book);
            let reading = of_kind(page.tree(), "ui.Reading")[0];
            assert_eq!(prop(reading, "face"), "Our Sans");
            assert_eq!(
                prop(reading, "scale"),
                "1.4",
                "the page is set at the text size times the face's own"
            );
            books.call(
                "set_font_shown",
                books.args(
                    "set_font_shown",
                    &[
                        ("lib", lib.clone()),
                        ("f", Value::resource(&added)),
                        ("shown", Value::Bool(false)),
                    ],
                ),
            );
            let mut page = books.book_window(&book);
            let settings = of_kind(page.tree(), "ui.Button")
                .into_iter()
                .find(|node| text_prop(node, "label") == "Reading settings")
                .expect("the page offers its settings")
                .key.clone();
            page.press(&settings).unwrap();
            page.poll_patches().unwrap();
            let dialog = of_kind(page.tree(), "ui.ModalDialog")
                .into_iter()
                .find(|node| flag_prop(node, "open") == Some(true) && text_prop(node, "title") == "Reading settings")
                .expect("the reader settings open");
            let menu = of_kind(dialog, "ui.MenuButton")
                .into_iter()
                .find(|menu| of_kind(menu, "ui.MenuItem").iter()
                    .any(|item| text_prop(item, "label") == "Serif"))
                .expect("the reader offers its visible faces");
            assert_eq!(text_prop(menu, "label"), "Our own sans");
            assert!(
                of_kind(menu, "ui.MenuItem")
                    .iter()
                    .all(|item| text_prop(item, "label") != "Our own sans"),
                "a hidden face leaves the reader's quick picker"
            );
            let settings = books.window("library_settings", vec![lib.clone()]);
            assert!(
                of_kind(settings.tree(), "ui.ListRow")
                    .iter()
                    .any(|row| text_prop(row, "title") == "Our own sans"),
                "the settings still offer a hidden face, to show again"
            );
            // A face the reader ships with stays; the person's own goes, with its row open.
            let serif = books.font_ref("serif");
            let refused = books.rt.invoke_action(
                &me(),
                (
                    books.app.action("remove_font").as_str(),
                    books.args(
                        "remove_font",
                        &[("lib", lib.clone()), ("f", Value::resource(&serif))],
                    ),
                ),
            );
            assert!(refused.is_err(), "a face the reader ships with is kept");
            let own = books.font_ref("Our Sans");
            books.call(
                "remove_font",
                books.args("remove_font", &[("lib", lib), ("f", Value::resource(&own))]),
            );
            assert!(!books.has_font("Our Sans"), "the person's own face goes");
        }

        phase the_page_is_set_the_way_its_reader_likes_it;
        {
            let books = Books::new();
            let lib = Value::resource(&books.lib);
            books.call("set_text_size", books.args("set_text_size", &[("lib", lib.clone()), ("size", Value::Float(3.0))]));
            let settings = books.window("library_settings", vec![lib.clone()]);
            let slider = of_kind(settings.tree(), "ui.Slider").into_iter()
                .find(|node| text_prop(node, "label") == "Text size").unwrap();
            assert_eq!(prop(slider, "value"), "2", "the control reflects the upper bound");
            books.call("set_face", books.args("set_face", &[("lib", lib.clone()), ("face", Value::text("literata"))]));
            books.call(
                "set_justified",
                books.args("set_justified", &[("lib", lib), ("on", Value::Bool(true))]),
            );
            let book = books.open();
            let window = books.book_window(&book);
            let reading = of_kind(window.tree(), "ui.Reading")[0];
            assert_eq!(prop(reading, "face"), "literata");
            assert_eq!(
                prop(reading, "mode"),
                "paged",
                "a window opens showing a page at a time"
            );
            assert_eq!(flag_prop(reading, "justified"), Some(true));
        }

        phase gutenberg_search_fills_the_books_found_online;
        {
            let books = Books::new();
            let action = books
                .app
                .meta()
                .actions
                .iter()
                .find(|action| action.name == "find_books")
                .expect("the app searches for books");
            assert_eq!(
                action.search.as_deref(),
                Some("Found"),
                "the app declares the search the system asks, and the kind its answers are"
            );
            books.call(
                "find_books",
                books.args(
                    "find_books",
                    &[("lib", Value::resource(&books.lib)), ("query", Value::text("tide glass"))],
                ),
            );
            let asked = books.device.requests();
            assert_eq!(
                books.rt.project(&books.rt.read(&books.lib, "found").unwrap())["count"],
                serde_json::json!(1),
                "the search's answer stands on the shelf's found list: {asked:?}"
            );
            assert!(
                asked.iter().any(|url| url.contains("gutendex.com") && url.contains("tide%20glass")),
                "the search is the one the query names: {asked:?}"
            );
            let result = books.found_online();
            let preview = books.window("found_page", vec![Value::resource(&result)]);
            let art = "https://www.gutenberg.org/cache/epub/1/cover.jpg";
            assert_eq!(books.said(&result, "cover"), art);
            assert_eq!(text_prop(of_kind(preview.tree(), "ui.Image")[0], "src"), art);
            assert_eq!(books.said(&result, "summary"), "A glass holds the sea.");
            assert_eq!(books.said(&result, "subjects"), "Sea stories");
            assert!(of_kind(preview.tree(), "ui.Button")
                .iter().any(|button| text_prop(button, "label") == "Download and read"));
            assert_eq!(books.device.requests(), asked, "a preview downloads nothing");
        }

        phase a_failed_catalogue_lookup_keeps_the_last_results_until_a_valid_reply;
        {
            let books = Books::new();
            let search = |words| {
                books.call("find_books", books.args("find_books", &[
                    ("lib", Value::resource(&books.lib)), ("query", Value::text(words)),
                ]));
            };
            books.device.reply_once(200, &SEARCH.replace("www.gutenberg.org/cache", "www.gutenberg.org.invalid/cache"));
            search("  Brontë & Co+  ");
            assert_eq!(books.said(&books.found_online(), "cover"), "");
            assert!(books.device.requests().iter().any(|url|
                url.ends_with("?search=Bront%C3%AB%20%26%20Co%2B")));
            let held = books.found_online();
            for (status, body) in [(503, ""), (200, "bad JSON"), (200, r#"{"results":null}"#)] {
                books.device.reply_once(status, body);
                search("lost");
                assert_eq!(books.found_online(), held);
                assert_eq!(books.said(&books.lib, "failed_query"), "lost");
            }
            books.device.reply_once(200, r#"{"results":[]}"#);
            search("lost");
            assert_eq!(books.said(&books.lib, "failed_query"), "");
            assert_eq!(books.said(&books.lib, "online_query"), "lost");
            let found = books.rt.read(&books.lib, "found").unwrap();
            assert_eq!(books.rt.project(&found)["count"], 0);
            let page = books.window("found_books", vec![Value::resource(&books.lib), found]);
            assert_eq!(of_kind(page.tree(), "ui.SearchButton").len(), 1);
            assert!(of_kind(page.tree(), "ui.TextInput").is_empty());
            assert_eq!(of_kind(page.tree(), "ui.EmptyState").len(), 1);
        }

        phase a_book_found_online_downloads_and_opens;
        {
            let books = Books::new();
            books.call(
                "find_books",
                books.args(
                    "find_books",
                    &[("lib", Value::resource(&books.lib)), ("query", Value::text("tide"))],
                ),
            );
            let found = books.found_online();
            books.device.reply_once(503, "");
            books.call("download_found", books.args("download_found", &[
                ("lib", Value::resource(&books.lib)), ("f", Value::resource(&found)),
            ]));
            assert_eq!(found, books.found_online(), "a failed download can be retried");
            let preview = books.window("found_page", vec![Value::resource(&found)]);
            assert_eq!(of_kind(preview.tree(), "ui.Banner").len(), 1);
            assert!(of_kind(preview.tree(), "ui.Button").iter()
                .any(|button| text_prop(button, "label") == "Try again"));
            let made = match books.call(
                "download_found",
                books.args(
                    "download_found",
                    &[("lib", Value::resource(&books.lib)), ("f", Value::resource(&found))],
                ),
            ) {
                InvokeOutcome::Done(Value::Opt(Some(held))) => {
                    returned_ref(InvokeOutcome::Done(*held))
                }
                other => panic!("the download made no book: {other:?}"),
            };
            let declared = books
                .app
                .meta()
                .actions
                .iter()
                .find(|action| action.name == "download_found")
                .expect("the app downloads a book it found");
            assert_eq!(
                declared.role.as_deref(),
                None,
                "the library's primary action is adding a book; a download shows what it made"
            );
            assert!(
                books
                    .device
                    .requests()
                    .iter()
                    .any(|url| url == "https://www.gutenberg.org/ebooks/1.epub"),
                "the download is the answer's own address: {:?}",
                books.device.requests()
            );
            assert_eq!(found, books.found_online(), "the result keeps its place after download");
            let saved = books.window("found_page", vec![Value::resource(&found)]);
            assert!(of_kind(saved.tree(), "ui.Banner").is_empty());
            assert!(of_kind(saved.tree(), "ui.Button").iter()
                .any(|button| text_prop(button, "label") == "Open in library"));

            books.call("find_books", books.args("find_books", &[
                ("lib", Value::resource(&books.lib)), ("query", Value::text("Ada")),
            ]));
            let again = books.found_online();
            let results = books.window("found_books", vec![
                Value::resource(&books.lib), books.rt.read(&books.lib, "found").unwrap(),
            ]);
            assert_eq!(text_prop(of_kind(results.tree(), "ui.ListRow")[0], "note"), "In library");
            let menu = of_kind(results.tree(), "ui.ContextMenu")[0];
            assert!(of_kind(menu, "ui.MenuItem").iter()
                .any(|item| text_prop(item, "label") == "Open in library"));
            let before = books.device.requests();
            match books.call("download_found", books.args("download_found", &[
                ("lib", Value::resource(&books.lib)), ("f", Value::resource(&again)),
            ])) {
                InvokeOutcome::Done(Value::Opt(Some(held))) => {
                    assert_eq!(returned_ref(InvokeOutcome::Done(*held)), made);
                }
                other => panic!("missing local copy: {other:?}"),
            }
            assert_eq!(books.device.requests(), before, "reopen without downloading again");
            let shelf = books.rt.project(&books.rt.read(&books.lib, "books").unwrap());
            assert_eq!(shelf["count"], serde_json::json!(1), "the book is on the shelf");
            let book = books.opened_books()[0].clone();
            assert_eq!(
                book, made,
                "the press lands on the book it downloaded, which the window opens"
            );
            assert_eq!(books.said(&book, "title"), "The Tide Glass");
            assert_eq!(books.said(&book, "language"), "en");
        }

        phase a_chapters_page_shows_its_words;
        {
            let books = Books::new();
            let book = books.open();
            let chapter = books.chapter(&book, 1);
            assert_eq!(books.said(&chapter, "title"), "The Tide");
            let mut window = books.window("chapter_page", vec![Value::resource(&chapter)]);
            let shell = window.tree();
            assert_eq!(text_prop(shell, "title"), "The Tide", "the page is the chapter's");
            assert!(of_kind(shell, "ui.Scroll").is_empty(), "the reader owns the scroll");
            let reading = of_kind(shell, "ui.Reading")[0];
            assert_eq!(flag_prop(reading, "flush"), Some(true));
            let key = reading.key.clone();
            let shell_key = shell.key.clone();
            let here = Value::List(vec![Value::Int(1), Value::Int(4)]);
            window.fire_with(&key, "showing", Some(&here)).unwrap();
            window.poll_patches().unwrap();
            window.fire_with(&shell_key, "search", Some(&Value::text("fog"))).unwrap();
            window.poll_patches().unwrap();
            let page = of_kind(window.tree(), "ui.Reading")[0];
            assert_eq!(number_prop(page, "reveal"), Some(1));
            assert_eq!(number_prop(page, "reveal_character"), Some(27));
            window.fire_with(&key, "moved", Some(&Value::Float(0.25))).unwrap();
            window.poll_patches().unwrap();
            let press = |window: &mut ViewInstance, label: &str| {
                let key = of_kind(window.tree(), "ui.Button").into_iter()
                    .find(|button| prop(button, "label") == label ||
                        button.props.get("description").and_then(Value::as_text) == Some(label))
                    .unwrap().key.clone();
                window.press(&key).unwrap();
                window.poll_patches().unwrap();
            };
            press(&mut window, "Return to passage");
            press(&mut window, "Read in The Tide Glass");
            assert_eq!(books.progress(&book, "chapter"), serde_json::json!(1));
            assert_eq!(books.progress(&book, "block"), serde_json::json!(1));
            assert_eq!(books.progress(&book, "character"), serde_json::json!(4));
        }

        phase a_marks_page_and_row_show_what_was_marked;
        {
            let books = Books::new();
            let book = books.open();
            books.call(
                "add_note",
                books.args(
                    "add_note",
                    &[
                        ("b", Value::resource(&book)),
                        ("chapter", Value::Int(0)),
                        (
                            "ranges",
                            Value::List(vec![Value::Int(1), Value::Int(0), Value::Int(8)]),
                        ),
                        ("color", Value::text("#f5d76e")),
                        ("text", Value::Rich(tilolang_runtime::rich::RichValue::from_text("Worth keeping"))),
                    ],
                ),
            );
            let mark = books.mark_of(&book);
            let row = books.window("mark_row", vec![Value::resource(&mark)]);
            assert_eq!(text_prop(row.tree(), "title"), "The tide");
            let page = books.window("mark_page", vec![Value::resource(&mark)]);
            let words: Vec<String> = of_kind(page.tree(), "ui.Text")
                .iter()
                .map(|node| text_prop(node, "value"))
                .collect();
            assert!(
                words.iter().any(|word| word == "Worth keeping"),
                "the mark's page says what it says: {words:?}"
            );
        }

        phase the_book_opens_where_the_person_left_it;
        {
            let books = Books::new();
            let book = books.open();
            let chapter = books.chapter(&book, 2);
            books.call(
                "read_chapter",
                books.args(
                    "read_chapter",
                    &[
                        ("b", Value::resource(&book)),
                        ("c", Value::resource(&chapter)),
                    ],
                ),
            );
            books.call(
                "show_passage",
                books.args(
                    "show_passage",
                    &[
                        ("b", Value::resource(&book)),
                        ("chapter", Value::Int(2)),
                        ("block", Value::Int(3)),
                    ],
                ),
            );
            assert_eq!(books.progress(&book, "chapter"), serde_json::json!(2));
            assert_eq!(books.progress(&book, "block"), serde_json::json!(3));
            let window = books.book_window(&book);
            let selected = of_kind(window.tree(), "ui.NavList")[0];
            assert_eq!(
                text_prop(selected, "selected"),
                "2",
                "the contents show the chapter the person left"
            );
            let reading = of_kind(window.tree(), "ui.Reading")[0];
            assert_eq!(
                reading.props.get("resume"),
                Some(&Value::List(vec![Value::Int(3), Value::Int(0)])),
                "the window resumes at the linked block even without a character argument"
            );
        }

        phase the_librarys_window_lists_its_shelf;
        {
            let books = Books::new();
            books.open();
            let window = books.window("library", vec![Value::resource(&books.lib)]);
            let titles: Vec<String> = of_kind(window.tree(), "ui.MediaCard")
                .iter()
                .map(|card| text_prop(card, "title"))
                .collect();
            assert_eq!(titles, ["The Tide Glass"], "the shelf shows its book");
        }

        phase choosing_books_changes_only_the_selection_and_confirms_shared_removal;
        {
            let books = Books::new();
            let first = books.open();
            // The same edition with an archive comment has a different content address.
            let mut other = tideglass();
            assert_eq!(other.pop(), Some(0));
            assert_eq!(other.pop(), Some(0));
            other.extend_from_slice(b"\x01\x00B");
            let second = returned_ref(books.call("open_book", books.args("open_book", &[
                ("lib", Value::resource(&books.lib)),
                ("file", Value::file(books.device.files.keeping("Second.epub", "application/epub+zip", &other))),
            ])));
            assert_ne!(first, second);
            let mut window = books.window("library", vec![Value::resource(&books.lib)]);
            let act = |window: &mut ViewInstance, kind: &str, label: &str, event: &str| {
                let key = of_kind(window.tree(), kind).into_iter()
                    .find(|node| text_prop(node, "label") == label)
                    .unwrap_or_else(|| panic!("missing {kind} {label}")).key.clone();
                window.fire(&key, event).unwrap();
                window.poll_patches().unwrap();
            };
            let press = |w: &mut ViewInstance, label: &str| act(w, "ui.Button", label, "press");
            assert_eq!(books.opened_books().len(), 2, "both editions remain on the shelf");
            let cover_size = |window: &ViewInstance| of_kind(window.tree(), "ui.MediaGrid")[0].props["size"].clone();
            let compact = cover_size(&window);
            let shelf = || books.window("library", vec![Value::resource(&books.lib)]);
            let mut mirror = shelf();
            press(&mut window, "Show list");
            mirror.poll_patches().unwrap();
            assert_eq!(of_kind(mirror.tree(), "ui.ListRow").len(), 2);
            drop(window);
            let mut window = shelf();
            assert_eq!(of_kind(window.tree(), "ui.ListRow").len(), 2, "reopen in list view");
            act(&mut window, "ui.MenuItem", "Large covers", "choose");
            let enlarged = cover_size(&window);
            assert_ne!(compact, enlarged);
            mirror.poll_patches().unwrap();
            assert_eq!(cover_size(&mirror), enlarged, "choosing a size also leaves list view");
            act(&mut mirror, "ui.MenuItem", "List", "choose");
            window.poll_patches().unwrap();
            press(&mut window, "Show covers");
            assert_eq!(cover_size(&shelf()), enlarged, "list view keeps the preferred size");
            act(&mut window, "ui.MenuItem", "Small covers", "choose");
            assert_eq!(cover_size(&shelf()), compact);
            act(&mut window, "ui.MenuItem", "Large covers", "choose");
            books.call("show_passage", books.args("show_passage", &[
                ("b", Value::resource(&first)), ("chapter", Value::Int(1)),
                ("block", Value::Int(1)), ("character", Value::Int(0)),
            ]));
            window.poll_patches().unwrap();
            let resume = of_kind(window.tree(), "ui.ListRow")[0];
            assert_eq!(text_prop(resume, "secondary"), "Ada Ferrer · The Tide");
            let options = of_kind(resume, "ui.MenuButton")[0];
            let context = of_kind(window.tree(), "ui.ContextMenu")[0];
            for menu in [options, context] {
                assert!(of_kind(menu, "ui.MenuItem").iter()
                    .any(|item| text_prop(item, "label") == "Mark unread"));
            }
            let unread = of_kind(context, "ui.MenuItem").into_iter()
                .find(|item| text_prop(item, "label") == "Mark unread").unwrap().key.clone();
            window.fire(&unread, "choose").unwrap();
            window.poll_patches().unwrap();
            assert!(of_kind(window.tree(), "ui.ListRow").is_empty(), "no book to resume");
            press(&mut window, "Select books");
            let card = of_kind(window.tree(), "ui.MediaCard")[0].key.clone();
            window.fire(&card, "activate").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(flag_prop(of_kind(window.tree(), "ui.MediaCard")[0], "selected"), Some(true));
            press(&mut window, "Show list");
            let rows = of_kind(window.tree(), "ui.ListRow");
            assert_eq!(rows.iter().map(|row| flag_prop(row, "choice")).collect::<Vec<_>>(),
                       [Some(true), Some(false)]);
            let other = rows[1].key.clone();
            window.fire(&other, "activate").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(text_prop(of_kind(window.tree(), "ui.NavShell")[0], "title"), "2 selected");
            press(&mut window, "Show covers");
            assert_eq!(cover_size(&window), enlarged, "selection keeps the chosen cover size");
            assert!(of_kind(window.tree(), "ui.MediaCard").iter().all(|c| flag_prop(c, "selected") == Some(true)));
            press(&mut window, "Clear selection");
            press(&mut window, "Select all");
            assert!(of_kind(window.tree(), "ui.MediaCard").iter().all(|c| flag_prop(c, "selected") == Some(true)));
            assert_eq!(text_prop(of_kind(window.tree(), "ui.NavShell")[0], "title"), "2 selected");
            let starred = |window: &ViewInstance| of_kind(window.tree(), "ui.MediaCard")
                .into_iter().filter(|card| card.props.contains_key("mark")).count();
            assert_eq!(starred(&window), 0, "selection is distinct from a favorite");
            press(&mut window, "Add to favorites");
            assert_eq!(starred(&window), 2, "the current shelf shows the change immediately");
            let select = |window: &mut ViewInstance, place: &str| {
                let key = of_kind(window.tree(), "ui.NavList")[0].key.clone();
                window.fire_with(&key, "select", Some(&Value::text(place))).unwrap();
                window.poll_patches().unwrap();
            };
            select(&mut window, "favorites");
            assert_eq!(of_kind(window.tree(), "ui.MediaCard").len(), 2, "both editions are favorites");
            press(&mut window, "Select books");
            press(&mut window, "Select all");
            act(&mut window, "ui.MenuItem", "Move to my archive", "choose");
            assert!(books.opened_books().is_empty());
            let mut peer = books.rt.open_view(&agent("scribe"), &books.app.view("library"),
                vec![Value::resource(&books.lib)]).unwrap();
            show_shelf(&mut peer);
            assert_eq!(of_kind(peer.tree(), "ui.MediaCard").len(), 2, "another reader keeps both editions");
            assert_eq!(cover_size(&peer), compact, "cover size belongs to the reader");
            assert_eq!(starred(&peer), 0, "another reader sees their own favorites");
            select(&mut window, "all");
            let empty = of_kind(window.tree(), "ui.EmptyState")[0].key.clone();
            window.fire(&empty, "act").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(of_kind(window.tree(), "ui.MediaCard").len(), 2);
            press(&mut window, "Select books");
            press(&mut window, "Select all");
            act(&mut window, "ui.MenuItem", "Return to my shelf", "choose");
            select(&mut window, "favorites");
            assert_eq!(of_kind(window.tree(), "ui.MediaCard").len(), 2, "favorites survived the archive");
            press(&mut window, "Select books");
            press(&mut window, "Select all");
            books.call("collect_book", books.args("collect_book", &[
                ("b", Value::resource(&first)), ("name", Value::text("Winter")),
            ]));
            window.poll_patches().unwrap();
            let close = |window: &mut ViewInstance, event: &str| {
                let key = of_kind(window.tree(), "ui.ModalDialog")[0].key.clone();
                window.fire(&key, event).unwrap();
                window.poll_patches().unwrap();
            };
            let choose_winter = |window: &mut ViewInstance, mixed, checked| {
                let dialog = of_kind(window.tree(), "ui.ModalDialog")[0];
                let winter = of_kind(dialog, "ui.ListRow").into_iter()
                    .find(|row| text_prop(row, "title") == "Winter").unwrap();
                assert_eq!(flag_prop(winter, "mixed"), Some(mixed));
                assert_eq!(flag_prop(winter, "choice"), Some(checked));
                let key = winter.key.clone();
                window.fire(&key, "activate").unwrap();
                window.poll_patches().unwrap();
            };
            press(&mut window, "Add to collection");
            choose_winter(&mut window, true, false);
            choose_winter(&mut window, false, true);
            choose_winter(&mut window, false, false);
            choose_winter(&mut window, true, false);
            close(&mut window, "act_secondary");
            press(&mut window, "Add to collection");
            choose_winter(&mut window, true, false);
            press(&mut window, "New collection");
            let field = of_kind(window.tree(), "ui.TextInput")[0].key.clone();
            for (name, enabled) in [(" winter ", false), ("Editions", true)] {
                window.edit(&field, &Value::text(name)).unwrap();
                window.poll_patches().unwrap();
                assert_eq!(flag_prop(of_kind(window.tree(), "ui.ModalDialog")[0], "primary_enabled"), Some(enabled));
            }
            close(&mut window, "act_primary");
            let selection = of_kind(window.tree(), "ui.NavShell")[0];
            assert_eq!(text_prop(selection, "title"), "2 selected");
            let back = selection.key.clone();
            window.fire_with(&back, "back", None).unwrap();
            window.poll_patches().unwrap();
            let winter = of_kind(window.tree(), "ui.NavItem").into_iter()
                .find(|row| text_prop(row, "label") == "Winter").unwrap();
            let winter_id = text_prop(winter, "key");
            select(&mut window, &winter_id);
            assert_eq!(of_kind(window.tree(), "ui.MediaCard").len(), 2);
            let place = of_kind(window.tree(), "ui.NavItem").into_iter()
                .find(|row| text_prop(row, "label") == "Editions").unwrap();
            let id = text_prop(place, "key");
            select(&mut window, &id);
            assert_eq!(of_kind(window.tree(), "ui.MediaCard").len(), 2, "one new collection holds both");
            press(&mut window, "Select books");
            let grid = of_kind(window.tree(), "ui.MediaGrid")[0].key.clone();
            window.fire_with(&grid, "select", Some(&Value::List(vec![Value::resource(&second)]))).unwrap();
            window.poll_patches().unwrap();
            act(&mut window, "ui.MenuItem", "Mark finished", "choose");
            select(&mut window, "finished");
            assert_eq!(of_kind(window.tree(), "ui.MediaCard").len(), 1);
            press(&mut window, "Select books");
            press(&mut window, "Select all");
            // Let the system ask exactly once. A declined request leaves both
            // the stored books and the selection intact.
            let dispatch = Dispatch::new();
            books.rt.set_foreign_invoker(dispatch.clone());
            for approve in [false, true] {
                let key = of_kind(window.tree(), "ui.MenuItem").into_iter()
                    .find(|node| text_prop(node, "label") == "Remove from shared library…")
                    .unwrap().key.clone();
                let InvokeOutcome::Asked(call) = window.fire(&key, "choose").unwrap() else {
                    panic!("removing books waits for the system confirmation");
                };
                assert!(of_kind(window.tree(), "ui.ModalDialog").is_empty());
                let shelf = books.rt.project(&books.rt.read(&books.lib, "books").unwrap());
                assert_eq!(shelf["count"], 2, "until approved, both books stay");
                if approve {
                    let (action, args) = dispatch.asked();
                    assert_eq!(action, books.app.action("remove_books"));
                    let result = books.rt.invoke_approved_through(&me(), None, (action, args), None).unwrap();
                    assert!(matches!(result, InvokeOutcome::Done(_)), "{result:?}");
                }
                books.rt.call_ended(&call, approve);
                window.poll_patches().unwrap();
            }
            assert_eq!(dispatch.len(), 2, "one confirmation for each press");
            let shelf = books.rt.project(&books.rt.read(&books.lib, "books").unwrap());
            assert_eq!(shelf["count"], 1);
            assert_eq!(shelf["items"][0]["id"], first.id_string());
        }

        phase a_reader_can_fill_an_empty_collection_and_return_to_their_filtered_shelf;
        {
            let books = Books::new();
            let book = books.open();
            let group = returned_ref(books.call("new_collection", books.args("new_collection", &[
                ("lib", Value::resource(&books.lib)), ("name", Value::text("  Winter reading  ")),
            ])));
            let mut window = books.window("library", vec![Value::resource(&books.lib)]);
            let select = |window: &mut ViewInstance, place: &str| {
                let key = of_kind(window.tree(), "ui.NavList")[0].key.clone();
                window.fire_with(&key, "select", Some(&Value::text(place))).unwrap();
                window.poll_patches().unwrap();
            };
            let cards = |window: &ViewInstance| of_kind(window.tree(), "ui.MediaCard").len();
            select(&mut window, "unread");
            assert_eq!(cards(&window), 1);
            select(&mut window, "reading");
            assert_eq!(cards(&window), 0);
            let folder = of_kind(window.tree(), "ui.NavItem").into_iter()
                .find(|row| text_prop(row, "label") == "Winter reading").unwrap();
            let id = text_prop(folder, "key");
            select(&mut window, &id);
            assert_eq!(cards(&window), 0);
            let press = |w: &mut ViewInstance, label: &str| {
                let key = of_kind(w.tree(), "ui.Button").into_iter()
                    .find(|button| text_prop(button, "label") == label)
                    .unwrap_or_else(|| panic!("missing {label}")).key.clone();
                w.fire(&key, "press").unwrap();
                w.poll_patches().unwrap();
            };
            let choose = |w: &mut ViewInstance| {
                let empty = of_kind(w.tree(), "ui.EmptyState")[0].key.clone();
                w.fire_with(&empty, "act", None).unwrap();
                w.poll_patches().unwrap();
            };
            choose(&mut window);
            let card = of_kind(window.tree(), "ui.MediaCard")[0];
            assert_eq!(flag_prop(card, "selected"), Some(false));
            let key = card.key.clone();
            window.fire(&key, "activate").unwrap();
            window.poll_patches().unwrap();
            press(&mut window, "Show list");
            assert_eq!(flag_prop(of_kind(window.tree(), "ui.ListRow")[0], "choice"), Some(true));
            let shell = of_kind(window.tree(), "ui.NavShell")[0].key.clone();
            window.fire_with(&shell, "back", None).unwrap();
            window.poll_patches().unwrap();
            assert!(!of_kind(window.tree(), "ui.EmptyState").is_empty(), "Back discards the draft");

            choose(&mut window);
            let choice = of_kind(window.tree(), "ui.ListRow")[0];
            assert_eq!(flag_prop(choice, "choice"), Some(false));
            let key = choice.key.clone();
            window.fire(&key, "activate").unwrap();
            window.poll_patches().unwrap();
            press(&mut window, "Save");
            press(&mut window, "Show covers");
            assert_eq!(cards(&window), 1);
            press(&mut window, "Choose books");
            assert_eq!(flag_prop(of_kind(window.tree(), "ui.MediaCard")[0], "selected"), Some(true));
            press(&mut window, "Clear selection");
            press(&mut window, "Cancel");
            assert_eq!(cards(&window), 1, "Cancel keeps the saved selection");

            press(&mut window, "Choose books");
            press(&mut window, "Clear selection");
            // Another window adds a book while this one removes the first.
            let salt = returned_ref(books.call("open_book", books.args("open_book", &[
                ("lib", Value::resource(&books.lib)),
                ("file", Value::file(books.device.files.keeping("Salt.epub", "application/epub+zip", &saltroad()))),
            ])));
            books.call("collect_book", books.args("collect_book", &[
                ("b", Value::resource(&salt)), ("name", Value::text("Winter reading")),
            ]));
            window.poll_patches().unwrap();
            let selected: Vec<_> = of_kind(window.tree(), "ui.MediaCard").into_iter()
                .filter(|card| flag_prop(card, "selected") == Some(true))
                .map(|card| text_prop(card, "title")).collect();
            assert_eq!(selected, [books.said(&salt, "title")], "untouched books follow other editors");
            press(&mut window, "Save");
            let remaining = of_kind(window.tree(), "ui.MediaCard");
            assert_eq!(remaining.len(), 1);
            assert_eq!(text_prop(remaining[0], "title"), books.said(&salt, "title"));
            books.call("rename_collection", books.args("rename_collection", &[
                ("g", Value::resource(&group)), ("name", Value::text("Winter favourites")),
            ]));
            window.poll_patches().unwrap();
            assert!(of_kind(window.tree(), "ui.Text").iter().any(|node| text_prop(node, "value") == "Winter favourites"));
            books.call("delete_collection", books.args("delete_collection", &[("g", Value::resource(&group))]));
            window.poll_patches().unwrap();
            assert_eq!(text_prop(of_kind(window.tree(), "ui.NavShell")[0], "title"), "All books");
            let library = books.opened_books();
            assert_eq!(library.len(), 2);
            assert!(library.contains(&book) && library.contains(&salt));
        }

        phase a_finished_book_leaves_a_shelf_that_hides_finished_books;
        {
            let books = Books::new();
            let book = books.open();
            books.call(
                "set_finished",
                books.args(
                    "set_finished",
                    &[
                        ("b", Value::resource(&book)),
                        ("finished", Value::Bool(true)),
                    ],
                ),
            );
            assert_eq!(
                books.progress(&book, "finished"),
                serde_json::json!(true),
                "the person finished the book"
            );
            assert_eq!(
                books.progress(&book, "who")["actor"]["member"]["person"],
                serde_json::json!("me"),
                "their press is kept as theirs"
            );
            let hiding = |hidden: bool| {
                books.call(
                    "set_hide_finished",
                    books.args(
                        "set_hide_finished",
                        &[
                            ("lib", Value::resource(&books.lib)),
                            ("hidden", Value::Bool(hidden)),
                        ],
                    ),
                )
            };
            hiding(true);
            let window = books.window("library", vec![Value::resource(&books.lib)]);
            assert!(
                of_kind(window.tree(), "ui.MediaCard").is_empty(),
                "a finished book is left off the shelf"
            );
            hiding(false);
            let window = books.window("library", vec![Value::resource(&books.lib)]);
            assert_eq!(
                of_kind(window.tree(), "ui.MediaCard").len(),
                1,
                "a finished book shows while the shelf keeps them"
            );
        }

        phase a_cover_is_previewed_until_the_reader_saves_the_form;
        {
            let books = Books::new();
            let book = books.open();
            let mut window = books.book_window(&book);
            let original = books.said(&book, "cover");
            let file = books.device.files.keeping("new.png", "image/png", b"new cover");
            let url = file.url();
            let open = |window: &mut ViewInstance| {
                let key = of_kind(window.tree(), "ui.MenuItem").into_iter()
                    .find(|node| text_prop(node, "label") == "Book details").unwrap().key.clone();
                window.fire(&key, "choose").unwrap();
                window.poll_patches().unwrap();
                assert_eq!(flag_prop(book_details(window.tree()), "primary_enabled"), Some(false));
            };
            let button = |window: &ViewInstance, label: &str| {
                of_kind(book_details(window.tree()), "ui.Button").into_iter()
                    .find(|node| text_prop(node, "label") == label).unwrap().key.clone()
            };
            let close = |window: &mut ViewInstance, event: &str| {
                let key = book_details(window.tree()).key.clone();
                window.fire(&key, event).unwrap();
                window.poll_patches().unwrap();
            };
            let preview = |window: &ViewInstance| {
                let dialog = book_details(window.tree());
                assert_eq!(flag_prop(dialog, "primary_enabled"), Some(true));
                assert_eq!(text_prop(of_kind(dialog, "ui.Image")[0], "src"), url);
            };
            open(&mut window);
            let pick = button(&window, "Choose a cover");
            books.device.files.pick(vec![file.clone()]);
            window.press(&pick).unwrap();
            window.poll_patches().unwrap();
            preview(&window);
            assert_eq!(books.said(&book, "cover"), original);
            books.device.files.pick(vec![]);
            window.press(&pick).unwrap();
            window.poll_patches().unwrap();
            preview(&window);
            books.device.files.refusing_chooser(Some("No access"));
            let error = window.press(&pick).unwrap_err();
            assert!(error.to_string().contains("No access"));
            books.device.files.refusing_chooser(None);
            preview(&window);
            close(&mut window, "act_secondary");
            assert_eq!(books.said(&book, "cover"), original);

            open(&mut window);
            books.device.files.pick(vec![file]);
            window.press(&button(&window, "Choose a cover")).unwrap();
            window.poll_patches().unwrap();
            books.call("set_author", books.args("set_author", &[
                ("b", Value::resource(&book)), ("author", Value::text("Another reader")),
            ]));
            window.poll_patches().unwrap();
            close(&mut window, "act_primary");
            assert_eq!(books.said(&book, "cover"), url);
            assert_eq!(books.said(&book, "author"), "Another reader");
            for event in ["dismiss", "act_primary"] {
                open(&mut window);
                window.press(&button(&window, "Remove cover")).unwrap();
                window.poll_patches().unwrap();
                let jacket = of_kind(book_details(window.tree()), "ui.Image")[0];
                assert_eq!(text_prop(jacket, "src"), "");
                assert_eq!(text_prop(jacket, "jacket_title"), "The Tide Glass");
                assert_eq!(text_prop(jacket, "jacket_author"), "Another reader");
                if event == "dismiss" {
                    let field = of_kind(book_details(window.tree()), "ui.TextInput")[0].key.clone();
                    window.edit(&field, &Value::text("  Winter Light  ")).unwrap();
                    window.poll_patches().unwrap();
                    let draft = of_kind(book_details(window.tree()), "ui.Image")[0];
                    assert_eq!(text_prop(draft, "jacket_title"), "Winter Light");
                    assert_eq!(text_prop(draft, "alt"), "Winter Light · Another reader");
                    assert_eq!(books.said(&book, "title"), "The Tide Glass");
                }
                assert_eq!(books.said(&book, "cover"), url);
                close(&mut window, event);
                assert_eq!(books.said(&book, "cover"), if event == "dismiss" { &url } else { "" });
            }
        }

        phase organizing_the_open_book_keeps_its_passage_and_updates_the_shelf;
        {
            let books = Books::new();
            let book = books.open();
            let mut reader = books.book_window(&book);
            let page = of_kind(reader.tree(), "ui.Reading")[0].key.clone();
            settle_page(&reader, &page, [1, 4, 49, 600, 0, 0, 3]);
            reader.poll_patches().unwrap();
            let star = of_kind(reader.tree(), "ui.Button").into_iter()
                .find(|node| text_prop(node, "label") == "Favorite").unwrap();
            assert_eq!(flag_prop(star, "toggled"), Some(false));
            let key = star.key.clone();
            reader.press(&key).unwrap();
            reader.poll_patches().unwrap();
            let jacket = of_kind(reader.tree(), "ui.Image")[0];
            assert_eq!(text_prop(jacket, "jacket_title"), "The Tide Glass");
            assert_eq!(text_prop(jacket, "jacket_author"), "Ada Ferrer");
            let menu = of_kind(reader.tree(), "ui.ContextMenu").into_iter()
                .find(|menu| of_kind(menu, "ui.MenuItem").iter()
                    .any(|item| text_prop(item, "label") == "Collections…")).unwrap();
            let items = of_kind(menu, "ui.MenuItem");
            let favorite = items.iter().find(|item| text_prop(item, "label") == "Favorite").unwrap();
            assert_eq!(flag_prop(favorite, "checked"), Some(true));
            let file = items.iter().find(|item| text_prop(item, "label") == "Collections…").unwrap().key.clone();
            reader.fire(&file, "choose").unwrap();
            reader.poll_patches().unwrap();
            let dialog = of_kind(reader.tree(), "ui.ModalDialog").into_iter()
                .find(|node| text_prop(node, "title") == "Collections").unwrap();
            let name = of_kind(dialog, "ui.TextInput")[0].key.clone();
            let save = dialog.key.clone();
            reader.edit(&name, &Value::text("Island stories")).unwrap();
            reader.poll_patches().unwrap();
            reader.fire(&save, "act_primary").unwrap();
            reader.poll_patches().unwrap();
            assert_eq!(of_kind(reader.tree(), "ui.Reading")[0].key, page);
            assert_eq!(books.progress(&book, "character"), serde_json::json!(4));
            let mut shelf = books.window("library", vec![Value::resource(&books.lib)]);
            let group = of_kind(shelf.tree(), "ui.NavItem").into_iter()
                .find(|node| text_prop(node, "label") == "Island stories").unwrap();
            let group_id = text_prop(group, "key");
            let list = of_kind(shelf.tree(), "ui.NavList")[0].key.clone();
            for id in ["favorites", &group_id] {
                shelf.fire_with(&list, "select", Some(&Value::text(id))).unwrap();
                shelf.poll_patches().unwrap();
                assert_eq!(text_prop(of_kind(shelf.tree(), "ui.MediaCard")[0], "title"), "The Tide Glass");
            }
        }

        phase a_books_details_are_edited_through_its_page;
        {
            let books = Books::new();
            let book = books.open();
            assert_eq!(books.said(&book, "title"), "The Tide Glass");
            let mut window = books.book_window(&book);
            // The page's own control opens the form, filled with what the book says now.
            let details = of_kind(window.tree(), "ui.MenuItem")
                .into_iter()
                .find(|button| text_prop(button, "label") == "Book details")
                .expect("the book's page offers its details")
                .key
                .clone();
            window.fire(&details, "choose").unwrap();
            window.poll_patches().unwrap();
            let dialog = book_details(window.tree());
            assert_eq!(text_prop(dialog, "title"), "Book details");
            assert!(
                matches!(
                    dialog.props.get("open"),
                    Some(Value::Bool(true))
                ),
                "the form stands open: {:?}",
                dialog.props
            );
            let title_field = of_kind(dialog, "ui.TextInput")[0].key.clone();
            window
                .edit(&title_field, &Value::text("The Tide Glass, corrected"))
                .unwrap();
            // A book without a title is not saved: the form's Save waits for one.
            window.edit(&title_field, &Value::text("   ")).unwrap();
            window.poll_patches().unwrap();
            let dialog = book_details(window.tree());
            assert!(
                matches!(
                    dialog.props.get("primary_enabled"),
                    Some(Value::Bool(false))
                ),
                "a book without a title cannot be saved: {:?}",
                dialog.props
            );
            window
                .edit(&title_field, &Value::text("The Tide Glass, corrected"))
                .unwrap();
            window.poll_patches().unwrap();
            let dialog = book_details(window.tree()).key.clone();
            window.fire(&dialog, "act_primary").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(
                books.said(&book, "title"),
                "The Tide Glass, corrected",
                "the page's Save writes the title the person typed"
            );
            let header = of_kind(window.tree(), "ui.NavShell")[0];
            assert_eq!(
                text_prop(header, "title"),
                "The Tide Glass, corrected",
                "the page is called what the book is called now"
            );
            // The rest of the book's facts are typed on it too.
            books.call(
                "set_author",
                books.args("set_author", &[("b", Value::resource(&book)), ("author", Value::text("Ada Ferrer"))]),
            );
            books.call(
                "set_subject",
                books.args("set_subject", &[("b", Value::resource(&book)), ("subject", Value::text("Fable"))]),
            );
            books.call(
                "set_language",
                books.args("set_language", &[("b", Value::resource(&book)), ("language", Value::text("de"))]),
            );
            assert_eq!(books.said(&book, "author"), "Ada Ferrer");
            assert_eq!(books.said(&book, "subject"), "Fable");
            assert_eq!(books.said(&book, "language"), "de");
            // The library stays open while a reader changes the cover in the details.
            let mut shelf = books.window("library", vec![Value::resource(&books.lib)]);
            let card = of_kind(shelf.tree(), "ui.MediaCard")[0];
            let jacket = card.props.get("picture").cloned();
            let portrait = card.props.get("aspect").expect("portrait card").clone();
            let picture = Value::file(books.device.files.keeping(
                "cover.png",
                "image/png",
                &[0x89, b'P', b'N', b'G'],
            ));
            books.call(
                "set_cover",
                books.args("set_cover", &[("b", Value::resource(&book)), ("picture", picture)]),
            );
            assert_ne!(books.said(&book, "cover"), "", "the picture stands on the book");
            shelf.poll_patches().unwrap();
            let artwork = of_kind(shelf.tree(), "ui.MediaCard")[0].props.get("picture").cloned();
            assert_ne!(artwork, jacket, "the open shelf picked up the new cover");
            let list = of_kind(shelf.tree(), "ui.Button").into_iter()
                .find(|button| text_prop(button, "label") == "Show list").unwrap().key.clone();
            shelf.fire(&list, "press").unwrap();
            shelf.poll_patches().unwrap();
            let row = of_kind(shelf.tree(), "ui.ListRow")[0];
            assert_eq!(row.props.get("aspect"), Some(&portrait));
            assert_eq!(row.props.get("picture"), artwork.as_ref());
            books.call(
                "clear_cover",
                books.args("clear_cover", &[("b", Value::resource(&book))]),
            );
            assert_eq!(books.said(&book, "cover"), "");
            shelf.poll_patches().unwrap();
            let row = of_kind(shelf.tree(), "ui.ListRow")[0];
            assert_eq!(row.props.get("picture"), jacket.as_ref());
            assert_eq!(row.props.get("aspect"), Some(&portrait));
        }

        phase a_note_is_edited_and_a_passage_is_copied;
        {
            let books = Books::new();
            let book = books.open();
            books.call(
                "highlight",
                books.args(
                    "highlight",
                    &[
                        ("b", Value::resource(&book)),
                        ("chapter", Value::Int(0)),
                        (
                            "ranges",
                            Value::List(vec![Value::Int(1), Value::Int(0), Value::Int(6)]),
                        ),
                        ("color", Value::text("#f5d76e")),
                    ],
                ),
            );
            let mark = books.mark_of(&book);
            books.call(
                "copy_passage",
                books.args("copy_passage", &[("text", Value::text("Worth keeping"))]),
            );
            assert_eq!(books.device.clip.text(), "Worth keeping");
            books.call(
                "edit_mark_text",
                books.args(
                    "edit_mark_text",
                    &[
                        ("b", Value::resource(&book)),
                        ("m", Value::resource(&mark)),
                        (
                            "text",
                            Value::Rich(tilolang_runtime::rich::RichValue::from_text(
                                "Edited note",
                            )),
                        ),
                    ],
                ),
            );
            assert_eq!(
                books.mark_field(&book, "text"),
                serde_json::json!("Edited note"),
                "the note says what its author wrote"
            );
        }

        phase the_windows_search_finds_passages_across_the_book_and_returns_to_the_start;
        {
            let books = Books::new();
            let book = books.open();
            let mut window = books.book_window(&book);
            let shell = of_kind(window.tree(), "ui.NavShell")[0].key.clone();
            let search = |window: &mut ViewInstance, words: &str| {
                window.fire_with(&shell, "search", Some(&Value::text(words))).unwrap();
                window.poll_patches().unwrap();
            };
            let step = |window: &mut ViewInstance, label: &str| {
                let key = of_kind(window.tree(), "ui.Button").into_iter()
                    .find(|button| prop(button, "label") == label).unwrap().key.clone();
                window.press(&key).unwrap();
                window.poll_patches().unwrap();
            };
            let at = |window: &ViewInstance, section: i64, block: i64, start: i64| {
                let page = of_kind(window.tree(), "ui.Reading")[0];
                assert_eq!(number_prop(page, "section"), Some(section));
                assert_eq!(number_prop(page, "reveal"), Some(block));
                assert_eq!(number_prop(page, "reveal_character"), Some(start));
                assert_eq!(page.props.get("active_match"), Some(&Value::List(vec![
                    Value::Int(block), Value::Int(start), Value::Int(start.saturating_add(3)),
                ])));
            };
            let reading = of_kind(window.tree(), "ui.Reading")[0].key.clone();
            let show = |window: &mut ViewInstance, block, character| {
                let position = Value::List(vec![Value::Int(block), Value::Int(character)]);
                window.fire_with(&reading, "showing", Some(&position)).unwrap();
                window.poll_patches().unwrap();
            };
            show(&mut window, 1, 4);
            search(&mut window, "the");
            at(&window, 0, 1, 24);
            assert!(of_kind(window.tree(), "ui.Button").into_iter()
                .all(|button| prop(button, "label") != "Return to passage"));
            search(&mut window, "");
            show(&mut window, 0, 0);
            search(&mut window, " THE ");
            at(&window, 0, 0, 0);
            assert!(of_kind(window.tree(), "ui.Text").into_iter()
                .any(|node| text_prop(node, "value") == "Match 1 of 129"));
            step(&mut window, "Next match");
            at(&window, 0, 1, 0);
            step(&mut window, "Next match");
            at(&window, 0, 1, 24);
            for _ in 0..3 {
                step(&mut window, "Previous match");
            }
            at(&window, 2, 13, 37);
            step(&mut window, "Next match");
            at(&window, 0, 0, 0);
            search(&mut window, "fog");
            at(&window, 1, 1, 27);
            step(&mut window, "Return to passage");
            let page = of_kind(window.tree(), "ui.Reading")[0];
            assert_eq!(number_prop(page, "section"), Some(0));
            assert_eq!(page.props.get("active_match"), Some(&Value::List(vec![])));
            step(&mut window, "Next match");
            at(&window, 1, 4, 69);
            for query in ["absent words", ""] {
                search(&mut window, query);
                let page = of_kind(window.tree(), "ui.Reading")[0];
                assert_eq!(number_prop(page, "section"), Some(1));
                assert_eq!(page.props.get("active_match"), Some(&Value::List(vec![])));
                assert!(of_kind(window.tree(), "ui.Button").into_iter()
                    .all(|button| prop(button, "label") != "Next match"));
            }
        }

        phase an_agents_place_is_kept_as_the_agents;
        {
            let books = Books::new();
            let book = books.open();
            let scribe = agent("scribe");
            books.call_as(
                &scribe,
                "set_finished",
                books.args(
                    "set_finished",
                    &[
                        ("b", Value::resource(&book)),
                        ("finished", Value::Bool(true)),
                    ],
                ),
            );
            assert_eq!(
                books.progress(&book, "who")["actor"]["member"]["agent"]["id"],
                serde_json::json!("scribe"),
                "the place is the agent's own: an agent's call records the agent, never a member it names"
            );
            // The person's shelf still lists the book: the agent finished its copy of the book's
            // place, not theirs.
            let window = books.window("library", vec![Value::resource(&books.lib)]);
            assert_eq!(
                of_kind(window.tree(), "ui.MediaCard").len(),
                1,
                "the book is still on the person's shelf"
            );
        }

    }
}
