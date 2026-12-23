//! The Disk Usage Analyzer (`apps/tl/disk-usage/app.tl`) end to end: a folder measured through
//! the device's engine, its folders on the donut and in the list, walking into them and back,
//! the chooser, and a folder that cannot be read.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::common::*;
    use tilolang_runtime::files::{Entry, FilesHost};
    use tilolang_runtime::host_work::{EngineHost, JobHandlers};
    use tilolang_runtime::value::ResourceRef;
    use tilolang_runtime::{InvokeOutcome, Runtime, UiNode, Value, ViewInstance};

    const SOURCE: &str = include_str!("../../../../apps/tl/disk-usage/app.tl");
    const RUNNING: &str = r#"{"state":"running","path":"/home/you","bytes":42000000000,"files":1430,"total":0,"unreadable":0,"why":""}"#;
    const DONE: &str = r#"{"state":"done","path":"/home/you","bytes":210300000000,"files":92127,"total":210300000000,"unreadable":3,"why":""}"#;
    const CANCELLED: &str = r#"{"state":"cancelled","path":"/home/you","bytes":42000000000,"files":1430,"total":0,"unreadable":0,"why":""}"#;

    /// The device's engine: what it was asked, how the scan it runs stands now, the folders a
    /// finished scan lists, and the actions the start named as the scan moves and ends.
    #[derive(Clone, Default)]
    struct Engine {
        asked: Rc<RefCell<Vec<(String, String)>>>,
        state: Rc<RefCell<String>>,
        entries: Rc<RefCell<String>>,
        cancelled: Rc<RefCell<Vec<String>>>,
        handlers: Rc<RefCell<Vec<JobHandlers>>>,
    }

    impl EngineHost for Engine {
        fn call(&self, _app: &str, op: &str, input: &str) -> Result<String, String> {
            self.asked
                .borrow_mut()
                .push((op.to_owned(), input.to_owned()));
            if op == "entries" {
                Ok(self.entries.borrow().clone())
            } else {
                Err(format!("`{op}` is no op this device answers now"))
            }
        }

        fn start(
            &self,
            _app: &str,
            op: &str,
            input: &str,
            handlers: &JobHandlers,
        ) -> Result<String, String> {
            self.asked
                .borrow_mut()
                .push((op.to_owned(), input.to_owned()));
            // The picked folder's walk is the app's own action, run here in batches.
            if handlers.step.is_some() {
                self.handlers.borrow_mut().push(handlers.clone());
                return Ok("files-1".to_owned());
            }
            if op == "scan" {
                self.handlers.borrow_mut().push(handlers.clone());
                Ok("scan-1".to_owned())
            } else {
                Err(format!("`{op}` is no op this device runs"))
            }
        }

        fn job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
            let said = || -> Result<String, String> {
                let answer = self.state.borrow().clone();
                if job != "scan-1" || answer.is_empty() {
                    return Err(format!("no job `{job}` runs on this device"));
                }
                Ok(answer)
            };
            Ok(said()
                .ok()
                .and_then(|said| tilolang_engine::record_of(job, &said)))
        }

        fn cancel(&self, job: &str) -> bool {
            self.cancelled.borrow_mut().push(job.to_owned());
            job == "scan-1"
        }
    }

    /// This device's folders: two levels of them, one folder that refuses, and nothing else.
    struct Disk;

    impl Disk {
        fn entry(name: &str, folder: bool) -> Entry {
            Self::sized(name, folder, 0)
        }

        /// An entry at `folder` of the picked tree `/chosen`, holding `size` bytes when it is a
        /// file.
        fn picked(folder: &str, name: &str, is_folder: bool, size: i64) -> Entry {
            Entry {
                name: name.to_owned(),
                path: format!("{folder}/{name}"),
                folder: is_folder,
                size,
                modified: 0,
                hidden: name.starts_with('.'),
            }
        }

        fn sized(name: &str, folder: bool, size: i64) -> Entry {
            Entry {
                name: name.to_owned(),
                path: format!("/home/you/{name}"),
                folder,
                size,
                modified: 0,
                hidden: name.starts_with('.'),
            }
        }
    }

    impl FilesHost for Disk {
        fn list(&self, path: &str) -> Result<Vec<Entry>, String> {
            match path {
                "~" | "/home/you" => Ok(vec![
                    Self::entry("Projects", true),
                    Self::entry("Videos", true),
                    Self::entry("notes.md", false),
                ]),
                "/home/you/Projects" => Ok(vec![Self::entry("tilo", true)]),
                // A folder the person picked: it and every folder under it are read as the
                // chooser opened them, with sizes the app's own process never sees.
                "/chosen" => Ok(vec![
                    Self::picked("/chosen", "alpha", true, 0),
                    Self::picked("/chosen", "beta", true, 0),
                    Self::picked("/chosen", "readme.txt", false, 10),
                    Self::picked("/chosen", ".secret", true, 0),
                ]),
                "/chosen/alpha" => Ok(vec![
                    Self::picked("/chosen/alpha", "deep", true, 0),
                    Self::picked("/chosen/alpha", "one.bin", false, 100),
                ]),
                "/chosen/alpha/deep" => Ok(vec![Self::picked(
                    "/chosen/alpha/deep",
                    "two.bin",
                    false,
                    1_000,
                )]),
                "/chosen/beta" => Ok(vec![Self::picked("/chosen/beta", "three.bin", false, 5)]),
                other => Err(format!("{other}: it is not granted")),
            }
        }

        fn stat(&self, path: &str) -> Result<Option<Entry>, String> {
            Ok(Some(Self::entry(path, true)))
        }

        fn read(&self, _path: &str) -> Result<Vec<u8>, String> {
            Err("no file".to_owned())
        }

        fn watch(&self, _path: &str, _run: &str) -> Result<String, String> {
            Ok("watch-1".to_owned())
        }
    }

    /// How many folders the wide picked tree holds.
    const WIDE_FOLDERS: i64 = 300;

    /// A picked tree of a few hundred folders, each with one file, so a walk read one folder at
    /// a time still ends in seconds.
    struct Wide;

    impl FilesHost for Wide {
        fn list(&self, path: &str) -> Result<Vec<Entry>, String> {
            if path == "/wide" {
                return Ok((0..WIDE_FOLDERS)
                    .map(|at| Disk::picked("/wide", &format!("folder-{at}"), true, 0))
                    .collect());
            }
            if let Some(folder) = path.strip_prefix("/wide/") {
                return Ok(vec![Disk::picked(
                    path,
                    &format!("{folder}.bin"),
                    false,
                    1_000,
                )]);
            }
            Err(format!("{path}: it is not granted"))
        }

        fn stat(&self, _path: &str) -> Result<Option<Entry>, String> {
            Ok(None)
        }

        fn read(&self, _path: &str) -> Result<Vec<u8>, String> {
            Err("no file".to_owned())
        }

        fn watch(&self, _path: &str, _run: &str) -> Result<String, String> {
            Ok("watch-1".to_owned())
        }
    }

    /// The app on a device: its window, its engine, and the folders it may read.
    struct Usage {
        rt: Runtime,
        app: App,
        root: ResourceRef,
        engine: Engine,
        raised: Raised,
    }

    impl Usage {
        fn new() -> Self {
            Self::with_files(Disk)
        }

        fn with_files(files: impl FilesHost + 'static) -> Self {
            let engine = Engine::default();
            let rt = Runtime::new(device_store(), TestAuthority::new()).unwrap();
            rt.set_engine(engine.clone());
            rt.set_device_files(files);
            let raised = Raised::default();
            rt.set_notices(raised.clone());
            // The session's own package, which Open Disks calls; nothing of it is read here.
            let session =
                tilolang_tilo::platform::session_package().expect("the session's package");
            rt.load_foreign(session.clone())
                .expect("the session's package loads");
            let app = App::compile(SOURCE, &[session]);
            app.load(&rt);
            // What this device measured is the device's own: its root stands under the device.
            let ty = app
                .meta()
                .types
                .iter()
                .find(|declared| declared.name == "Analyzer")
                .expect("the analyzer type")
                .id
                .clone();
            let root = rt
                .create_root_at(&rt.device_root_doc(&app.meta().app, &ty), &ty)
                .expect("this device's analyzer");
            Self {
                rt,
                app,
                root,
                engine,
                raised,
            }
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap()
        }

        fn act(&self, action: &str, args: Vec<Value>) {
            self.call(action, args);
        }

        /// The device runs what the scan's start named, now that it stands as its engine says of
        /// it: the handler it kept, filled with the job's record.
        fn moves(&self, handler: fn(&JobHandlers) -> Option<serde_json::Value>) {
            let kept = {
                let kept = self.engine.handlers.borrow();
                handler(kept.last().expect("a start came before its job moved"))
                    .expect("the scan's start named this handler")
            };
            let said = self.engine.state.borrow().clone();
            let record = tilolang_engine::record_of("scan-1", &said).expect("a job record");
            let call = self
                .rt
                .job_call(&kept, &record)
                .expect("the handler's call");
            self.rt
                .invoke_action(&me(), call)
                .expect("the handler runs");
        }

        /// The scan moved on, as far as the engine's last word says.
        fn moved(&self) {
            self.moves(|handlers| handlers.progress.clone());
        }

        /// The scan ended, as the engine's last word says.
        fn ended(&self) {
            self.moves(|handlers| handlers.done.clone());
        }

        fn text(&self, field: &str) -> String {
            match self.rt.read(&self.root, field).unwrap() {
                Value::Text(text) => text,
                other => panic!("{field} is text, not {other:?}"),
            }
        }

        fn int(&self, field: &str) -> i64 {
            match self.rt.read(&self.root, field).unwrap() {
                Value::Int(n) => n,
                other => panic!("{field} is a number, not {other:?}"),
            }
        }

        fn view(&self) -> ViewInstance {
            self.rt
                .open_view(
                    &me(),
                    &self.app.view("analyzer"),
                    vec![Value::resource(&self.root)],
                )
                .unwrap()
        }

        /// The folders the app keeps in `field`, with `named` of each.
        fn kept(&self, field: &str, named: &str) -> Vec<String> {
            let Value::List(items) = self.rt.read(&self.root, field).unwrap() else {
                panic!("{field} is a list");
            };
            items
                .iter()
                .map(|held| {
                    let Value::Ref(r) = held else {
                        panic!("{field} holds folders, not {held:?}")
                    };
                    match self.rt.read(&r.target, named).unwrap() {
                        Value::Text(text) => text,
                        other => panic!("{named} is text, not {other:?}"),
                    }
                })
                .collect()
        }
    }

    /// The first node under `tree` whose words or events `wanted` names.
    fn any_node<'a>(tree: &'a UiNode, wanted: &dyn Fn(&UiNode) -> bool) -> Option<&'a UiNode> {
        if wanted(tree) {
            return Some(tree);
        }
        tree.children
            .iter()
            .find_map(|child| any_node(child, wanted))
    }

    /// Whether any prop of any node is the text `wanted`.
    fn any_prop_text(tree: &UiNode, wanted: &str) -> bool {
        tree.props
            .values()
            .any(|value| matches!(value, Value::Text(text) if text.contains(wanted)))
            || tree
                .children
                .iter()
                .any(|child| any_prop_text(child, wanted))
    }

    /// What a finished scan of the home folder lists, largest first: ten folders.
    fn done_entries() -> String {
        let entries: [(&str, i64, i64); 10] = [
            ("Projects", 84_200_000_000, 48_310),
            ("Videos", 48_600_000_000, 1_204),
            ("Photos", 31_800_000_000, 9_870),
            ("Downloads", 19_400_000_000, 2_615),
            ("Documents", 8_700_000_000, 4_132),
            ("Music", 5_100_000_000, 1_086),
            (".cache", 3_900_000_000, 12_408),
            (".local", 3_400_000_000, 6_121),
            ("Desktop", 2_600_000_000, 214),
            ("Files in this folder", 1_200_000_000, 156),
        ];
        let entries = entries
        .iter()
        .map(|(name, bytes, files)| {
            format!(r#"{{"name":"{name}","path":"/home/you/{name}","bytes":{bytes},"files":{files}}}"#)
        })
        .collect::<Vec<_>>()
        .join(",");
        format!("[{entries}]")
    }

    tilo_test_env::scenario! {
        fn a_folder_is_measured_walked_and_remembered;

        phase opening_a_place_measures_it_as_a_job;
        {
            let t = Usage::new();
            t.act("open_place", vec![Value::resource(&t.root), Value::text("/home/you")]);
            assert_eq!(t.text("folder"), "/home/you");
            assert_eq!(t.text("label"), "you");
            assert_eq!(t.text("root"), "/home/you", "the place starts the chain");
            assert_eq!(t.text("job"), "scan-1", "the measuring runs as a job on the device");
            assert_eq!(
                t.engine.asked.borrow().as_slice(),
                [("scan".to_owned(), r#"{"path":"/home/you"}"#.to_owned())],
                "the device is asked for the folder, as the app names it"
            );
        }

        phase the_job_s_moves_write_the_folders_largest_first_and_the_rest_as_one;
        {
            let t = Usage::new();
            *t.engine.state.borrow_mut() = RUNNING.to_owned();
            t.act("open_place", vec![Value::resource(&t.root), Value::text("/home/you")]);
            t.moved();
            assert_eq!(t.text("job"), "scan-1", "a measuring still runs");
            assert_eq!(t.int("seen_bytes"), 42_000_000_000);
            assert_eq!(t.int("seen_files"), 1430);
            assert!(t.kept("entries", "name").is_empty(), "nothing shows until it ends");
            *t.engine.state.borrow_mut() = DONE.to_owned();
            *t.engine.entries.borrow_mut() = done_entries();
            t.ended();
            assert_eq!(t.text("job"), "", "the measuring ended");
            assert_eq!(t.int("total"), 210_300_000_000);
            assert_eq!(t.int("files"), 92_127);
            assert_eq!(t.int("unreadable"), 3);
            let kept = t.kept("entries", "name");
            assert_eq!(kept.len(), 9, "the eight largest folders and the rest: {kept:?}");
            assert_eq!(kept.first().map(String::as_str), Some("Projects"));
            assert_eq!(kept.last().map(String::as_str), Some("Other folders"));
            assert_eq!(t.kept("recents", "path"), ["/home/you"], "the folder is remembered");
        }

        phase stopping_a_measuring_cancels_the_device_job;
        {
            let t = Usage::new();
            *t.engine.state.borrow_mut() = RUNNING.to_owned();
            t.act("open_place", vec![Value::resource(&t.root), Value::text("/home/you")]);
            t.act("stop", vec![Value::resource(&t.root)]);
            assert_eq!(t.engine.cancelled.borrow().as_slice(), ["scan-1".to_owned()]);
            *t.engine.state.borrow_mut() = CANCELLED.to_owned();
            t.ended();
            assert_eq!(t.text("job"), "");
            assert!(t.text("notice").contains("Stopped"), "the window says it stopped");
        }

        phase a_folder_that_cannot_be_read_says_why;
        {
            let t = Usage::new();
            *t.engine.state.borrow_mut() =
                r#"{"state":"failed","path":"/secret","bytes":0,"files":0,"total":0,"unreadable":1,"why":"it is not granted"}"#.to_owned();
            t.act("analyze", vec![
                Value::resource(&t.root),
                Value::text("/secret"),
                Value::text("secret"),
            ]);
            t.ended();
            assert_eq!(t.text("trouble"), "it is not granted");
            assert_eq!(t.text("job"), "");
            // The shell tells the person who made the analyzer, once, and it opens it.
            let raised = t.raised.notices();
            assert_eq!(raised.len(), 1, "one notice: {raised:?}");
            assert_eq!(
                raised[0].title, "Disk Usage Analyzer",
                "the notice names the app"
            );
            assert_eq!(raised[0].body, "it is not granted", "in the device's words");
            assert_eq!(
                raised[0].opens.doc, t.root.doc,
                "and it opens the analyzer"
            );
        }

        phase asking_for_a_folder_is_the_systems_chooser;
        {
            let t = Usage::new();
            let view = t.view();
            // The window's own button asks the system for a folder and measures what it
            // answers; the app keeps no picker of its own.
            let chooser = any_node(view.tree(), &|node| {
                node.kind == "ui.Button"
                    && node.props.get("label") == Some(&Value::text("Choose a folder"))
            })
            .expect("the places page offers to choose a folder");
            assert!(
                chooser.events.contains_key("press"),
                "the button asks for a folder: {:?}",
                chooser.props
            );
            assert!(
                t.app.meta().actions.iter().all(|action| !matches!(
                    action.name.as_str(),
                    "choose" | "go" | "pick" | "cancel_choose" | "read_picker"
                )),
                "the app keeps no folder browser of its own"
            );
        }

        phase the_window_shows_the_places_the_donut_and_the_folders;
        {
            let t = Usage::new();
            let mut view = t.view();
            assert!(!of_kind(view.tree(), "ui.NavShell").is_empty(), "the window is the app's shell");
            assert!(any_prop_text(view.tree(), "Home"), "the home place is offered");
            assert!(any_prop_text(view.tree(), "File system"), "the file system is offered");
            *t.engine.state.borrow_mut() = DONE.to_owned();
            *t.engine.entries.borrow_mut() = done_entries();
            t.act("open_place", vec![Value::resource(&t.root), Value::text("/home/you")]);
            t.ended();
            view.poll_patches().unwrap();
            assert!(!of_kind(view.tree(), "ui.PieChart").is_empty(), "the folders are a donut");
            assert!(any_prop_text(view.tree(), "84.2 GB"), "a folder says what it takes");
            assert!(any_prop_text(view.tree(), "Other folders"), "the rest is one part");
            assert!(
                any_prop_text(view.tree(), "3 items couldn’t be read"),
                "what could not be read is said"
            );
        }

        phase the_window_says_what_it_is_measuring_and_offers_stop;
        {
            let t = Usage::new();
            *t.engine.state.borrow_mut() = RUNNING.to_owned();
            t.act("open_place", vec![Value::resource(&t.root), Value::text("/home/you")]);
            t.moved();
            let view = t.view();
            assert!(any_prop_text(view.tree(), "Measuring"), "the window says so");
            assert!(any_prop_text(view.tree(), "42 GB"), "how far it got is said");
            assert!(any_prop_text(view.tree(), "Stop"), "and the way to stop it");
        }

        phase a_picked_folder_is_walked_through_the_files_service;
        {
            let t = Usage::new();
            t.act(
                "measure_choice",
                vec![Value::resource(&t.root), Value::text("/chosen")],
            );
            assert_eq!(t.text("folder"), "/chosen", "the folder the chooser answered");
            assert_eq!(t.text("job"), "files-1", "the walk runs as a job while it reads");
            assert_eq!(t.int("seen_bytes"), 10, "what stands at the top is counted at once");
            // The walk's batches read the folders one at a time, and the next runs as soon as
            // the one before it answers.
            let mut batches = 0_usize;
            while t.rt.pump_step_job() {
                batches = batches.saturating_add(1);
                assert!(batches < 100, "the walk ends");
            }
            assert_eq!(t.text("job"), "", "the walk ended");
            assert_eq!(
                t.int("total"),
                1_115,
                "every file under every folder is summed: 10 + 100 + 1,000 + 5"
            );
            assert_eq!(t.int("files"), 4, "and each counted once");
            assert_eq!(t.int("seen_bytes"), 1_115, "the progress ended at the total");
            let Value::List(items) = t.rt.read(&t.root, "entries").unwrap() else {
                panic!("the folders are a collection");
            };
            let mut by_name: Vec<(String, i64, i64)> = items
                .iter()
                .map(|held| {
                    let Value::Ref(r) = held else {
                        panic!("a folder, not {held:?}")
                    };
                    let read = |field: &str| match t.rt.read(&r.target, field).unwrap() {
                        Value::Text(text) => (i64::try_from(text.len()).unwrap(), text),
                        Value::Int(n) => (n, String::new()),
                        other => panic!("{field}: {other:?}"),
                    };
                    let (_, name) = read("name");
                    (name, read("bytes").0, read("files").0)
                })
                .collect();
            assert_eq!(by_name.iter().map(|row| row.1).sum::<i64>(), t.int("total"));
            assert_eq!(by_name.iter().map(|row| row.2).sum::<i64>(), t.int("files"));
            by_name.sort();
            assert_eq!(
                by_name,
                [
                    ("Files in this folder".to_owned(), 10, 1),
                    ("alpha".to_owned(), 1_100, 2),
                    ("beta".to_owned(), 5, 1)
                ],
                "the breakdown includes loose files once alongside each subtree"
            );
            assert!(
                !by_name.iter().any(|(name, ..)| name == ".secret"),
                "a hidden folder is left out"
            );
        }

        phase a_tree_of_a_few_hundred_folders_is_walked_in_seconds;
        {
            let t = Usage::with_files(Wide);
            let began = std::time::Instant::now();
            t.act(
                "measure_choice",
                vec![Value::resource(&t.root), Value::text("/wide")],
            );
            assert_eq!(t.text("job"), "files-1", "the walk runs as a job");
            // Each batch reads a folder and moves the counters at once, so a tree of hundreds
            // shows its progress while it is read, not only when the whole tree is done.
            assert!(t.rt.pump_step_job(), "a first batch runs");
            let seen = t.int("seen_files");
            assert!(
                seen > 0 && seen < WIDE_FOLDERS,
                "the first batch's files are counted at once: {seen}"
            );
            assert_ne!(t.text("job"), "", "the walk goes on after that batch");
            let mut batches = 1_usize;
            while t.rt.pump_step_job() {
                batches = batches.saturating_add(1);
                assert!(batches < 10_000, "the walk ends");
            }
            assert_eq!(t.text("job"), "", "the walk ended");
            assert_eq!(t.int("files"), WIDE_FOLDERS, "every folder's file is counted");
            assert_eq!(t.int("total"), 1_000 * WIDE_FOLDERS, "and what they take");
            assert_eq!(t.int("seen_bytes"), t.int("total"), "the progress ended at the total");
            let took = began.elapsed();
            assert!(
                took < std::time::Duration::from_secs(5),
                "a few hundred folders walk as fast as the files service answers, not one a \
                 second: {took:?}"
            );
        }

        phase a_relative_folder_is_refused;
        {
            let t = Usage::new();
            let refused = t
                .rt
                .invoke_action(
                    &me(),
                    (
                        t.app.action("analyze").as_str(),
                        vec![
                            Value::resource(&t.root),
                            Value::text("photos"),
                            Value::text("photos"),
                        ],
                    ),
                )
                .unwrap_err()
                .to_string();
            assert!(
                refused.contains("named by its path from the root (~ or /)"),
                "{refused}"
            );
            assert_eq!(t.text("folder"), "", "nothing is measured");
            assert!(t.engine.asked.borrow().is_empty(), "the device is asked nothing");
        }

        phase the_window_names_what_it_shows_and_holds_its_actions;
        {
            let t = Usage::new();
            let actions = &t.app.meta().actions;
            for (name, label) in [
                ("back", "Go back"),
                ("home", "Show places"),
                ("open_disks", "Open Disks"),
                ("open_place", "Analyze folder"),
            ] {
                let action = actions
                    .iter()
                    .find(|action| action.name == name)
                    .unwrap_or_else(|| panic!("no action {name}"));
                assert_eq!(action.label, label, "{name}");
            }
            assert!(
                t.app.meta().uses.iter().any(|used| used == "so.tilo.session"),
                "Open Disks reaches the session, which opens it"
            );
            // A measured folder names the window; the places page is the app's own title.
            *t.engine.state.borrow_mut() = DONE.to_owned();
            *t.engine.entries.borrow_mut() = "[]".to_owned();
            t.act("open_place", vec![Value::resource(&t.root), Value::text("/home/you")]);
            t.ended();
            assert_eq!(t.text("label"), "you", "the window is named for the folder measured");
        }

    phase walking_into_a_folder_keeps_the_way_back;
    {
        let t = Usage::new();
        *t.engine.state.borrow_mut() = DONE.to_owned();
        *t.engine.entries.borrow_mut() = done_entries();
        t.act("open_place", vec![Value::resource(&t.root), Value::text("/home/you")]);
        t.ended();
        let Value::List(items) = t.rt.read(&t.root, "entries").unwrap() else {
            panic!("entries are a list");
        };
        let Some(Value::Ref(projects)) = items.first() else {
            panic!("a folder stands first");
        };
        let projects = (*projects.target).clone();
        t.act("drill", vec![Value::resource(&t.root), Value::resource(&projects)]);
        assert_eq!(t.text("folder"), "/home/you/Projects");
        assert_eq!(t.text("root"), "/home/you", "the chain still starts at the place");
        t.act("back", vec![Value::resource(&t.root)]);
        assert_eq!(t.text("folder"), "/home/you", "back one folder");
        t.act("back", vec![Value::resource(&t.root)]);
        assert_eq!(t.text("folder"), "", "back from the place shows it again");
    }

    phase a_measured_folder_is_remembered_on_this_device;
    {
        let t = Usage::new();
        assert!(
            t.root.doc.starts_with(&format!("devices/local/{}/root-", t.app.meta().app)),
            "the analyzer is this device's: {}",
            t.root.doc
        );
        *t.engine.state.borrow_mut() = DONE.to_owned();
        *t.engine.entries.borrow_mut() = "[]".to_owned();
        for path in ["/home/you", "/home/you"] {
            t.act("open_place", vec![Value::resource(&t.root), Value::text(path)]);
            t.ended();
        }
        assert_eq!(
            t.kept("recents", "path"),
            ["/home/you"],
            "a folder measured again is remembered once"
        );
        t.act("open_place", vec![Value::resource(&t.root), Value::text("/home/you/Videos")]);
        t.ended();
        assert_eq!(
            t.kept("recents", "path"),
            ["/home/you", "/home/you/Videos"],
            "the newest is remembered first"
        );

        // A place is offered as a place, not again among the recent folders.
        let t = Usage::new();
        *t.engine.state.borrow_mut() = DONE.to_owned();
        *t.engine.entries.borrow_mut() = "[]".to_owned();
        t.act("open_place", vec![Value::resource(&t.root), Value::text("/")]);
        t.ended();
        t.act("home", vec![Value::resource(&t.root)]);
        let view = t.view();
        assert!(
            !any_prop_text(view.tree(), "Recent"),
            "the file system is listed as the place it is"
        );
    }
    }
}
