//! The App Store (`apps/tl/store`) end to end: the sources it reads, the changes it starts, the
//! reports it keeps and the window that shows them. The device's work is a fake engine that
//! answers as the session's does, so what the app asks and what it does with the answer are both
//! seen here.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::common::*;
    use tilolang_runtime::blob::FileValue;
    use tilolang_runtime::host_work::{EngineHost, JobHandlers};
    use tilolang_runtime::run::WebRequest;
    use tilolang_runtime::web::{WebReply, WebTransport};
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value, ViewInstance};

    const SOURCE: &str = include_str!("../../../../apps/tl/store/app.tl");
    const VIEWS: &str = include_str!("../../../../apps/tl/store/views.tl");

    /// One Tilo app this workspace runs, with a newer version offered.
    const NOTES: &str = r#"{
      "identity": "so.tilo.notes", "name": "Notes", "summary": "Notes written together",
      "description": "Notes.", "developer": "Tilo", "license": "", "categories": ["Productivity"],
      "icon": "https://artwork.invalid/notes.png", "screenshots": [], "homepage": "https://tilo.sh",
      "source_code": "", "origin": "tilo", "registry": "Tilo main", "branch": "stable",
      "user_managed": true, "trust": "publisher_signed",
      "versions": ["{\"version\":\"0.2.0\",\"released\":\"\",\"root\":\"aa\",\"surface\":\"bb\",\"size\":44040192,\"runtime\":\"\",\"download\":\"\"}"],
      "available": "0.2.0", "installed": "0.1.0", "pinned": false, "fetched": "0.1.0",
      "runnable": true, "processors": "", "awaiting_developer": false, "featured": 0,
      "updated": "", "publisher": "cc", "digest": "dd", "bot": false,
      "bot_triggers": [], "bot_apps": [], "bot_connectors": [], "bot_appearance": false,
      "runtime": "", "updatable": true, "trouble": "",
      "supported_languages": ["en", "de"]
    }"#;

    /// A Flathub app this computer cannot run, as Flathub's own catalogue names it.
    const SPOTIFY: &str = r#"{
      "app_id": "com.spotify.Client", "name": "Spotify", "summary": "Music for everyone",
      "description": "Music for everyone.", "developer_name": "Spotify",
      "project_license": "proprietary", "main_categories": "AudioVideo",
      "icon": "https://artwork.invalid/spotify.png", "arches": ["aarch64"]
    }"#;

    /// A Flathub app this computer runs, as Flathub's own catalogue names it.
    const GLADE: &str = r#"{
      "app_id": "org.gnome.Glade", "name": "Glade", "summary": "Build GTK interfaces",
      "description": "Build GTK interfaces.", "developer_name": "The GNOME Project",
      "project_license": "GPL-2.0-or-later", "main_categories": ["Development", "Graphics"],
      "icon": "https://artwork.invalid/glade.png", "arches": ["x86_64", "aarch64"]
    }"#;

    /// A Flathub app of a Tilo app's own name: the Tilo app is the one a person gets.
    const OTHER_NOTES: &str = r#"{
      "app_id": "org.example.Notes", "name": "Notes", "summary": "Notes, elsewhere",
      "description": "Notes, elsewhere.", "developer_name": "Somebody",
      "project_license": "MIT", "main_categories": "Office",
      "icon": "https://artwork.invalid/notes.png", "arches": ["x86_64"]
    }"#;

    /// What Flathub's search answers for its one page of apps.
    fn search() -> String {
        let hit = |text: &str| serde_json::from_str::<serde_json::Value>(text).expect("a hit");
        serde_json::json!({
            "hits": [hit(SPOTIFY), hit(GLADE), hit(OTHER_NOTES)],
            "query": "", "processingTimeMs": 1, "hitsPerPage": 500, "page": 1,
            "totalPages": 1, "totalHits": 3
        })
        .to_string()
    }

    /// What Flathub says of one app: its `AppStream` document.
    const APPSTREAM: &str = r#"{
      "description": "<p>Build <em>GTK</em> interfaces quickly.</p>",
      "developer_name": "The GNOME Project",
      "project_license": "GPL-2.0-or-later",
      "urls": {"homepage": "https://glade.gnome.org"},
      "screenshots": [{"imgDesktopUrl": "https://artwork.invalid/glade-1.png"},
                      {"url": "https://artwork.invalid/glade-2.png"},
                      {"url": "http://insecure.invalid/no.png"}],
      "releases": [{"version": "3.40.0", "description": "<p>Faster loading &amp; saving</p>"},
                   {"version": "3.38.2", "description": "Fixes"}]
    }"#;

    /// What Flatpak says one of Flathub's apps asks for.
    const SUMMARY: &str = r#"{"arches": ["x86_64", "aarch64"], "download_size": 4194304,
        "installed_size": 12582912,
        "metadata": {"permissions": {"filesystems": ["home"], "shared": ["network", "ipc"],
                                     "sockets": ["x11"]}}}"#;

    /// A package a person handed the Store.
    const LOCAL: &str = r#"{
      "identity": "so.tilo.local", "name": "Local app", "summary": "", "description": "",
      "developer": "", "license": "", "categories": [], "icon": "", "screenshots": [],
      "homepage": "", "source_code": "", "origin": "local", "registry": "Local package",
      "branch": "stable", "user_managed": true, "trust": "attestor",
      "versions": ["{\"version\":\"0.1.0\",\"released\":\"\",\"root\":\"ee\",\"surface\":\"\",\"size\":10,\"runtime\":\"\",\"download\":\"\"}"],
      "available": "0.1.0", "installed": "", "pinned": false, "fetched": "",
      "runnable": true, "processors": "", "awaiting_developer": false, "featured": 0,
      "updated": "", "publisher": "ff", "digest": "", "bot": false,
      "bot_triggers": [], "bot_apps": [], "bot_connectors": [], "bot_appearance": false,
      "runtime": "", "updatable": false, "trouble": ""
    }"#;

    /// An app a configured repository offers.
    const EDITOR: &str = r#"{
      "identity": "org.example.Editor", "name": "Editor", "summary": "Edit documents",
      "description": "", "developer": "", "license": "", "categories": [],
      "icon": "", "screenshots": [], "homepage": "", "source_code": "", "origin": "remote",
      "registry": "flathub", "branch": "stable", "user_managed": true,
      "trust": "configured_remote",
      "versions": ["{\"version\":\"2.0\",\"released\":\"\",\"root\":\"\",\"surface\":\"\",\"size\":0,\"runtime\":\"\",\"download\":\"\"}"],
      "available": "2.0", "installed": "", "pinned": false, "fetched": "",
      "runnable": true, "processors": "", "awaiting_developer": false, "featured": 0,
      "updated": "", "publisher": "", "digest": "", "bot": false,
      "bot_triggers": [], "bot_apps": [], "bot_connectors": [], "bot_appearance": false,
      "runtime": "", "updatable": false, "trouble": ""
    }"#;

    fn catalogue(missing: &[String]) -> String {
        serde_json::json!({
            "items": [NOTES],
            "remotes": [],
            "status": "Store refreshed.", "trouble": "", "flatpak": true, "flatpak_trouble": "",
            "unanswered": missing, "expired": []
        })
        .to_string()
    }

    fn one() -> String {
        serde_json::json!({ "item": NOTES }).to_string()
    }

    fn details() -> String {
        serde_json::json!({
            "description": "Notes you write alone or together.",
            "developer": "Tilo", "license": "MIT", "homepage": "https://tilo.sh",
            "source_code": "https://code.tilo.so/tilo/tilo", "size": 44_040_192,
            "installed_size": 12_582_912,
            "screenshots": ["https://artwork.invalid/one.png"],
            "permissions": [r#"{"what":"network","broad":false}"#],
            "releases": [r#"{"version":"0.2.0","notes":"Faster search"}"#],
            "runtime": "tilo-runtime/2026.07", "runtime_registry": "Tilo main", "digest": "dd",
            "supported_languages": ["en", "de"]
        })
        .to_string()
    }

    fn remotes() -> String {
        serde_json::json!({
            "remotes": [r#"{"name":"flathub","title":"Flathub","url":"https://dl.flathub.org/repo/","scope":"device","enabled":true,"trouble":""}"#],
            "flatpak": true, "trouble": ""
        })
        .to_string()
    }

    fn browse() -> String {
        serde_json::json!({ "items": [EDITOR] }).to_string()
    }

    fn review(unverified: bool) -> String {
        let mut item: serde_json::Value = serde_json::from_str(LOCAL).expect("the item reads");
        if unverified {
            item["trust"] = "unverified".into();
            item["key"] = "ab12 cd34 ef56 7890".into();
        }
        serde_json::json!({ "item": item.to_string(), "root": "ee", "trouble": "" }).to_string()
    }

    fn prepared() -> String {
        serde_json::json!({
            "operation": r#"{"kind":"file_report"}"#, "registry": "Tilo main", "trouble": ""
        })
        .to_string()
    }

    fn case() -> String {
        serde_json::json!({
            "case": "case-1", "status": "Quarantined", "situation": "", "trouble": ""
        })
        .to_string()
    }

    /// The device's engine: what it was asked, and the answers it gives.
    #[derive(Clone, Default)]
    struct Engine {
        asked: Rc<RefCell<Vec<(String, String, String)>>>,
        /// The jobs started, by their id, and the state the next ask answers.
        done: Rc<RefCell<bool>>,
        /// What each start named to run as its job moves and ends.
        handlers: Rc<RefCell<Vec<JobHandlers>>>,
        /// Whether the sources answer at all.
        unreachable: Rc<RefCell<bool>>,
        /// The registries that did not answer the catalogue's read, by name.
        missing: Rc<RefCell<Vec<String>>>,
        /// Whether this computer refuses to stop the job once it is under way.
        unstoppable: Rc<RefCell<bool>>,
        /// Whether a handed package is from a publisher nobody the workspace trusts vouches for.
        unverified: Rc<RefCell<bool>>,
        /// A local refusal carries only the reason, with no item to show.
        review_refusal: Rc<RefCell<Option<&'static str>>>,
        /// Whether the device lost its jobs: Tilo restarted while they ran.
        lost: Rc<RefCell<bool>>,
    }

    impl Engine {
        fn ops(&self) -> Vec<String> {
            self.asked
                .borrow()
                .iter()
                .map(|(kind, op, _)| format!("{kind}:{op}"))
                .collect()
        }

        fn input_of(&self, op: &str) -> String {
            self.asked
                .borrow()
                .iter()
                .find(|(_, named, _)| named == op)
                .map(|(_, _, input)| input.clone())
                .unwrap_or_default()
        }
    }

    impl EngineHost for Engine {
        fn call(&self, _app: &str, op: &str, input: &str) -> Result<String, String> {
            self.asked
                .borrow_mut()
                .push(("call".to_owned(), op.to_owned(), input.to_owned()));
            if *self.unreachable.borrow() && op == "catalogue" {
                return Err("the sources are unreachable".to_owned());
            }
            match op {
                "catalogue" => Ok(catalogue(&self.missing.borrow())),
                "one" | "runtime" => Ok(one()),
                "details" => Ok(details()),
                "remotes" => Ok(remotes()),
                "browse" => Ok(browse()),
                "review" if self.review_refusal.borrow().is_some() => {
                    Ok(serde_json::json!({"trouble": *self.review_refusal.borrow()}).to_string())
                }
                "review" | "reference" => Ok(review(*self.unverified.borrow())),
                "prepare-report" => Ok(prepared()),
                "report-status" => Ok(case()),
                "block" => Ok("{}".to_owned()),
                other => Err(format!("`{other}` is no op this device runs")),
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
                .push(("start".to_owned(), op.to_owned(), input.to_owned()));
            match op {
                "catalogue" | "install" | "update" | "uninstall" | "pin" | "unpin"
                | "install-runtime" | "update-all" | "remote-add" | "remote-enable"
                | "remote-remove" => {
                    self.handlers.borrow_mut().push(handlers.clone());
                    Ok("job-1".to_owned())
                }
                other => Err(format!("`{other}` is no job this device runs")),
            }
        }

        fn job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
            if *self.lost.borrow() {
                return Ok(Some(lost_job(job)));
            }
            let said = || -> Result<String, String> {
                if job != "job-1" {
                    return Err(format!("no job `{job}`"));
                }
                if *self.done.borrow() {
                    Ok(
                        r#"{"state":"done","done":1,"total":1,"why":"","status":"Done."}"#
                            .to_owned(),
                    )
                } else {
                    Ok(
                        r#"{"state":"running","done":0,"total":1,"why":"","status":"Working."}"#
                            .to_owned(),
                    )
                }
            };
            Ok(said()
                .ok()
                .and_then(|said| tilolang_engine::record_of(job, &said)))
        }

        fn cancel(&self, job: &str) -> bool {
            job == "job-1" && !*self.unstoppable.borrow()
        }
    }

    /// Flathub, as the app reads it over the web: its catalogue and one app's page.
    #[derive(Clone, Default)]
    struct Flathub {
        asked: Rc<RefCell<Vec<WebRequest>>>,
        /// Whether Flathub answers at all.
        offline: Rc<RefCell<bool>>,
    }

    impl WebTransport for Flathub {
        fn fetch(&self, request: &WebRequest) -> WebReply {
            self.asked.borrow_mut().push(request.clone());
            if *self.offline.borrow() {
                return WebReply {
                    status: 503,
                    status_text: "Service Unavailable".to_owned(),
                    headers: Vec::new(),
                    body: Vec::new(),
                };
            }
            let body = if request.url.contains("/api/v2/search") {
                search()
            } else if request.url.contains("/api/v2/appstream/") {
                APPSTREAM.to_owned()
            } else if request.url.contains("/api/v2/summary/") {
                SUMMARY.to_owned()
            } else {
                "{}".to_owned()
            };
            WebReply {
                status: 200,
                status_text: "OK".to_owned(),
                headers: Vec::new(),
                body: body.into_bytes(),
            }
        }
    }

    struct Market {
        rt: Runtime,
        app: App,
        root: ResourceRef,
        engine: Engine,
        flathub: Flathub,
    }

    impl Market {
        fn new() -> Self {
            let authority = TestAuthority::new();
            let rt = Runtime::new(ResourceStore::in_memory(), authority.clone()).unwrap();
            let engine = Engine::default();
            // The device answers every job as done at once: what the app does with an ending is
            // this test's subject, not a wait.
            *engine.done.borrow_mut() = true;
            rt.set_engine(engine.clone());
            let flathub = Flathub::default();
            rt.set_web(flathub.clone());
            rt.set_clock(|| "2026-11-24T09:30:00Z".to_owned());
            let device = Files::default();
            rt.set_blobs(device);
            // The platform's own packages: the session the app opens, the device whose language
            // and processor it reads, and the settings its catalogue is read in.
            let platform =
                tilolang_tilo::platform::platform_packages().expect("the platform packages read");
            let package = |app: &str| {
                platform
                    .iter()
                    .find(|package| package.app == app)
                    .unwrap_or_else(|| panic!("{app} is a platform package"))
                    .clone()
            };
            let device_package = package("so.tilo.device");
            let settings = package("so.tilo.settings.sections");
            rt.load_foreign(device_package.clone())
                .expect("the device loads");
            rt.load_foreign(settings.clone()).expect("settings loads");
            rt.set_reading(
                &ResourceRef::parse_id("host-info", "so.tilo.device#HostInfo")
                    .expect("the host's address"),
                r#"{"hostname":"Laptop","arch":"x86_64"}"#,
            )
            .expect("the host's facts read");
            rt.set_reading(
                &ResourceRef::parse_id(
                    "settings/appearance",
                    "so.tilo.settings.sections#Appearance",
                )
                .expect("the appearance's address"),
                r#"{"language":"en-US"}"#,
            )
            .expect("the language reads");
            rt.set_reading(
                &ResourceRef::parse_id("session:apps", "so.tilo.device#Apps")
                    .expect("the apps address"),
                r#"{"installed": [], "refused": ""}"#,
            )
            .expect("the apps reading is set");
            let session = tilolang_tilo::platform::session_package().expect("the session package");
            rt.load_foreign(session.clone()).expect("the session loads");
            let app = App::compile(
                &format!("{SOURCE}\n{VIEWS}"),
                &[session, device_package, settings],
            );
            authority.trust(&app.load(&rt));
            let root = rt.create_root("Store").unwrap();
            Self {
                rt,
                app,
                root,
                engine,
                flathub,
            }
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap()
        }

        fn call_root(&self, action: &str) -> InvokeOutcome {
            self.call(action, vec![Value::resource(&self.root)])
        }

        fn try_call(&self, action: &str, args: Vec<Value>) -> Result<InvokeOutcome, String> {
            let id = self.app.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .map_err(|error| format!("{error:?}"))
        }

        /// Reads the sources and takes in what they found, as a window does.
        fn read(&self) {
            self.call_root("refresh");
            self.ended("done", &done_words());
        }

        /// The job the device started last moved on, as `record` says it stands: the handler the
        /// start named, filled with the job, invoked as the person who started it.
        fn moves(
            &self,
            handler: impl Fn(&JobHandlers) -> Option<serde_json::Value>,
            record: &serde_json::Value,
        ) {
            let kept = handler(
                self.engine
                    .handlers
                    .borrow()
                    .last()
                    .expect("the device started a job"),
            )
            .expect("the start named this handler");
            let call = self.rt.job_call(&kept, record).unwrap();
            self.rt.invoke_action(&me(), call).unwrap();
        }

        /// The job the device started last ended, as the engine says it stands.
        fn ended(&self, state: &str, detail: &serde_json::Value) {
            let record = serde_json::json!({
                "id": "job-1", "op": "change", "state": state, "detail": detail,
            });
            self.moves(|handlers| handlers.done.clone(), &record);
        }

        /// The job the device started last moved on, as the engine says it stands.
        fn moved(&self, detail: &serde_json::Value) {
            let record = serde_json::json!({
                "id": "job-1", "op": "change", "state": "running", "detail": detail,
            });
            self.moves(|handlers| handlers.progress.clone(), &record);
        }

        fn apps(&self) -> Vec<ResourceRef> {
            self.list(&self.root, "apps")
        }

        fn remotes(&self) -> Vec<ResourceRef> {
            self.list(&self.root, "remotes")
        }

        fn list(&self, r: &ResourceRef, field: &str) -> Vec<ResourceRef> {
            match self.rt.read(r, field).unwrap() {
                Value::List(items) => items
                    .into_iter()
                    .filter_map(|item| match item {
                        Value::Ref(r) => Some(std::rc::Rc::unwrap_or_clone(r.target)),
                        _ => None,
                    })
                    .collect(),
                other => panic!("{field} reads {other:?}"),
            }
        }

        fn app(&self, identity: &str) -> ResourceRef {
            self.apps()
                .into_iter()
                .find(|a| self.text(a, "identity") == identity)
                .unwrap_or_else(|| panic!("no app {identity}"))
        }

        /// The texts a set or a list field holds.
        fn texts(&self, r: &ResourceRef, field: &str) -> Vec<String> {
            match self.rt.read(r, field).unwrap() {
                Value::List(items) => items
                    .into_iter()
                    .filter_map(|v| v.as_text().map(str::to_owned))
                    .collect(),
                other => panic!("{field} reads {other:?}"),
            }
        }

        fn window(&self) -> ViewInstance {
            let mut window = self
                .rt
                .open_view(
                    &me(),
                    &self.app.view("catalogue"),
                    vec![Value::resource(&self.root)],
                )
                .unwrap();
            window.set_lazy_rows(false).unwrap();
            window
        }

        fn page(&self, a: &ResourceRef) -> ViewInstance {
            let mut window = self
                .rt
                .open_view(&me(), &self.app.view("app_page"), vec![Value::resource(a)])
                .unwrap();
            window.set_lazy_rows(false).unwrap();
            window
        }
    }

    impl Reads for Market {
        fn rt(&self) -> &Runtime {
            &self.rt
        }
    }

    fn rows(tree: &tilolang_runtime::UiNode) -> Vec<String> {
        of_kind(tree, "ui.ListRow")
            .iter()
            .filter_map(|node| node.props.get("title").and_then(Value::as_text))
            .map(str::to_owned)
            .collect()
    }

    /// A job the device holds no record of, which its process did not start: lost when Tilo
    /// restarted while it ran, as the app's process reads it.
    fn lost_job(job: &str) -> serde_json::Value {
        serde_json::json!({
            "id": job, "state": "failed",
            "detail": { "why": "Tilo restarted before it finished" },
        })
    }

    /// The engine's word when a job ends: what it came to, in the line the app keeps.
    fn done_words() -> serde_json::Value {
        serde_json::json!({"state": "done", "done": 1, "total": 1, "why": "", "status": "Done."})
    }

    #[test]
    fn opening_a_fresh_local_review_needs_no_details_request_or_approval() {
        let m = Market::new();
        *m.engine.unverified.borrow_mut() = true;
        let file = Value::file(FileValue::new(
            "local.tapp",
            "application/vnd.tilo.package",
            10,
            "h1",
        ));
        let InvokeOutcome::Done(Value::Ref(made)) =
            m.call("import_package", vec![Value::resource(&m.root), file])
        else {
            panic!("the file opens its review");
        };
        let local = &made.target;
        assert_eq!(m.text(local, "origin"), "local");
        assert!(!m.flag(local, "details_read"));
        let opened = m.rt.opened_action(&local.ty).unwrap();
        assert!(m.rt.allows_opening(&me(), local));
        let result =
            m.rt.invoke_action(&me(), (opened.as_str(), vec![Value::resource(local)]))
                .unwrap();
        assert!(matches!(result, InvokeOutcome::Done(_)), "{result:?}");
        let page = dump(m.page(local).tree());
        assert!(page.contains("Install reviewed package"), "{page}");
        assert!(!page.contains("Package verified"), "{page}");
        assert_eq!(m.engine.ops(), ["call:review"]);
        assert!(m.flathub.asked.borrow().is_empty());
    }

    #[test]
    fn a_refused_package_shows_the_reason_without_offering_install() {
        let m = Market::new();
        let first = Value::file(FileValue::new(
            "local.tapp",
            "application/vnd.tilo.package",
            10,
            "h1",
        ));
        m.call("import_package", vec![Value::resource(&m.root), first]);
        assert_eq!(m.text(&m.root, "reviewed_app"), "so.tilo.local");
        *m.engine.review_refusal.borrow_mut() = Some("app-package-signature");
        let file = Value::file(FileValue::new(
            "other.tapp",
            "application/vnd.tilo.package",
            10,
            "h1",
        ));
        m.call("import_package", vec![Value::resource(&m.root), file]);
        assert_eq!(m.text(&m.root, "command_trouble"), "app-package-signature");
        let page = dump(m.window().tree());
        assert!(page.contains("signature doesn't match"), "{page}");
        assert_eq!(m.text(&m.root, "reviewed_app"), "");
        let old_page = dump(m.page(&m.app("so.tilo.local")).tree());
        assert!(!old_page.contains("Install reviewed package"));
        assert!(
            m.try_call("install_reviewed", vec![Value::resource(&m.root)])
                .is_err()
        );
        assert_eq!(m.engine.ops(), ["call:review", "call:review"]);
    }

    #[test]
    fn ordinary_jobs_cannot_replay_an_earlier_local_install() {
        let m = Market::new();
        *m.engine.unverified.borrow_mut() = true;
        let file = Value::file(FileValue::new(
            "local.tapp",
            "application/vnd.tilo.package",
            10,
            "h1",
        ));
        m.call("import_package", vec![Value::resource(&m.root), file]);
        m.call_root("install_reviewed");
        let input = m.engine.input_of("install");
        assert!(!input.is_empty());
        m.ended("done", &done_words());
        assert_eq!(m.text(&m.root, "reviewed_app"), "");
        let local = m.app("so.tilo.local");
        let ids = &m.app.compiled.ids;
        for variant in ["AppJob.install", "AppJob.update", "AppJob.install_runtime"] {
            let job = Value::Enum(tilolang_runtime::EnumValue {
                ty: ids.get("AppJob").unwrap().to_owned(),
                variant: ids.get(variant).unwrap().to_owned(),
                fields: std::collections::BTreeMap::new(),
            });
            let before = m.engine.ops();
            m.call(
                "begin",
                vec![Value::resource(&local), job, Value::text(&input)],
            );
            assert!(
                m.text(&local, "failed")
                    .contains("Review this exact package")
            );
            assert_eq!(
                m.engine.ops(),
                before,
                "{variant} reused a file after its review was cleared"
            );
        }
    }

    tilo_test_env::scenario! {
        fn the_store_reads_its_sources_and_shows_what_they_offer;

        phase the_sources_are_read_as_a_job_and_what_they_found_reaches_the_catalogue;
        {
            let m = Market::new();
            let started = m.call_root("refresh");
            assert!(matches!(started, InvokeOutcome::Done(_)));
            assert_eq!(m.text(&m.root, "reading"), "job-1", "the read runs as a job");
            assert!(
                m.engine.ops().contains(&"start:catalogue".to_owned()),
                "{:?}",
                m.engine.ops()
            );
            m.moved(&serde_json::json!({
                "state": "running", "done": 0, "total": 1, "why": "", "status": "Working.",
            }));
            assert_eq!(
                m.text(&m.root, "status"),
                "Working.",
                "the banner says how far the read is"
            );
            m.ended("done", &done_words());
            assert_eq!(m.text(&m.root, "reading"), "", "the read is over");
            assert_eq!(m.text(&m.root, "status"), "Store refreshed.");
            assert!(m.flathub.asked.borrow().is_empty(), "updates never wait for Flathub");
            assert_eq!(m.apps().len(), 1);
            m.call_root("read_flathub");
            let apps = m.apps();
            assert_eq!(
                apps.len(),
                3,
                "the Tilo app and two of Flathub's, never a second Notes; trouble: {:?}, status: {:?}, web requests: {}",
                m.text(&m.root, "trouble"),
                m.text(&m.root, "status"),
                m.flathub.asked.borrow().len()
            );
            let notes = m.app("so.tilo.notes");
            assert_eq!(m.text(&notes, "name"), "Notes");
            assert_eq!(m.text(&notes, "available"), "0.2.0");
            assert_eq!(m.text(&notes, "installed"), "0.1.0");
            assert!(m.flag(&notes, "updatable"), "a newer version is offered");
            // Flathub's catalogue is read over the web, one page asked for by a POST.
            let asked = m.flathub.asked.borrow().clone();
            assert_eq!(asked.len(), 1, "one page of Flathub's catalogue");
            assert!(asked[0].url.starts_with("https://flathub.org/api/v2/search?locale=en"));
            let page: serde_json::Value =
                serde_json::from_str(asked[0].body.as_deref().expect("a body")).unwrap();
            assert_eq!(page["page"], 1);
            assert_eq!(page["hits_per_page"], 48);
            let glade = m.app("org.gnome.Glade");
            assert_eq!(m.text(&glade, "origin"), "flathub");
            assert_eq!(m.text(&glade, "registry"), "Flathub");
            assert_eq!(m.text(&glade, "summary"), "Build GTK interfaces");
            assert!(m.flag(&glade, "runnable"), "built for x86_64");
            assert_eq!(m.texts(&glade, "categories"), ["Development", "Graphics"]);
            let spotify = m.app("com.spotify.Client");
            assert!(!m.flag(&spotify, "runnable"), "built for other processors");
            assert!(m.text(&spotify, "trouble").contains("only built for aarch64"));
            assert!(m.flag(&m.root, "flatpak"), "this computer has Flatpak");
        }

        phase an_app_s_page_reads_what_its_source_says_once;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            m.call("show_details", vec![Value::resource(&notes)]);
            assert_eq!(
                m.text(&notes, "description"),
                "Notes you write alone or together."
            );
            assert_eq!(m.text(&notes, "license"), "MIT");
            assert!(m.flag(&notes, "details_read"));
            match m.rt.read(&notes, "screenshots").unwrap() {
                Value::List(shots) => assert_eq!(shots.len(), 1),
                other => panic!("screenshots read {other:?}"),
            }
            let permissions = m.list(&notes, "permissions");
            assert_eq!(permissions.len(), 1);
            assert_eq!(m.text(&permissions[0], "what"), "network");
            let releases = m.list(&notes, "releases");
            assert_eq!(m.text(&releases[0], "version"), "0.2.0");
        }

        phase a_flatpak_opens_only_when_its_desktop_entry_arrives;
        {
            let m = Market::new();
            m.read();
            m.call_root("read_flathub");
            let glade = m.app("org.gnome.Glade");
            let apps = ResourceRef::parse_id("session:apps", "so.tilo.device#Apps").unwrap();
            use tilolang_tilo::dispatched::{CallLink, Dispatched};
            use tilo_actions::remote::{InvokeArgument, InvokeRequest};

            struct Session(Rc<RefCell<Vec<InvokeRequest>>>);
            impl CallLink for Session {
                fn send(&self, _: &str, request: InvokeRequest) -> Result<(), String> {
                    self.0.borrow_mut().push(request);
                    Ok(())
                }
            }

            let requests = Rc::new(RefCell::new(Vec::new()));
            let session = tilolang_tilo::platform::session_package().unwrap();
            let mut callees = tilolang_tilo::call::Callees::default();
            callees.apps.insert(session.app.clone(), session);
            m.rt.set_foreign_invoker(Dispatched::new(
                "studio".to_owned(),
                Rc::new(callees),
                Rc::default(),
                Session(Rc::clone(&requests)),
            ));
            for (entries, expected, absent) in [
                (vec!["org.gnome.GladeExtra.desktop"], "Install", "Open"),
                (vec!["org.gnome.Glade"], "Open", "Install"),
                (vec![], "Install", "Open"),
            ] {
                m.rt.set_reading(&apps, &serde_json::json!({
                    "installed": [], "refused": "", "flatpak_available": true,
                    "flatpaks": entries,
                }).to_string()).unwrap();
                let page = m.page(&glade);
                let buttons = of_kind(page.tree(), "ui.Button")
                    .iter()
                    .filter_map(|button| button.props.get("label").and_then(Value::as_text))
                    .collect::<Vec<_>>();
                assert!(buttons.contains(&expected), "{buttons:?}");
                assert!(!buttons.contains(&absent), "{buttons:?}");
                if let Some(open) = button_key_opt(page.tree(), "Open") {
                    page.fire(&open, "press").unwrap();
                }
            }
            let calls = requests.borrow();
            let [call] = calls.as_slice() else {
                panic!("expected one launch, got {}", calls.len());
            };
            assert_eq!(call.target.provider, tilo_actions::remote::SESSION_ACTIONS_PROVIDER);
            assert_eq!(call.target.address.resource, "desktop:chrome");
            assert_eq!(call.target.address.action, "open-app");
            let InvokeArgument::Json(args) = &call.argument else {
                panic!("Open takes named arguments")
            };
            assert_eq!(args.get("app").and_then(serde_json::Value::as_str), Some("host:org.gnome.Glade"));
        }

        phase a_flathub_app_s_page_reads_its_own_documents;
        {
            let m = Market::new();
            m.read();
            m.call_root("read_flathub");
            let glade = m.app("org.gnome.Glade");
            m.call("show_details", vec![Value::resource(&glade)]);
            assert!(m.flag(&glade, "details_read"), "the page read its documents");
            assert_eq!(m.text(&glade, "description"), "Build GTK interfaces quickly.");
            assert_eq!(m.text(&glade, "developer"), "The GNOME Project");
            assert_eq!(m.text(&glade, "license"), "GPL-2.0-or-later");
            assert_eq!(m.text(&glade, "homepage"), "https://glade.gnome.org");
            assert_eq!(
                m.texts(&glade, "screenshots"),
                [
                    "https://artwork.invalid/glade-1.png",
                    "https://artwork.invalid/glade-2.png"
                ],
                "the screenshots an https address names"
            );
            match m.rt.read(&glade, "size").unwrap() {
                Value::Int(size) => assert_eq!(size, 4_194_304, "the bytes its source downloads"),
                other => panic!("size reads {other:?}"),
            }
            match m.rt.read(&glade, "installed_size").unwrap() {
                Value::Int(size) => assert_eq!(size, 12_582_912, "the bytes it takes installed"),
                other => panic!("installed_size reads {other:?}"),
            }
            let page = m.page(&glade);
            let properties: Vec<(String, String)> = of_kind(page.tree(), "ui.Property")
                .iter()
                .filter_map(|property| {
                    let label = property.props.get("label").and_then(Value::as_text)?;
                    let value = property.props.get("value").and_then(Value::as_text)?;
                    Some((label.to_owned(), value.to_owned()))
                })
                .collect();
            assert!(
                properties
                    .iter()
                    .any(|(label, value)| label == "Installed size" && value == "12.5 MB"),
                "the page says the bytes it takes installed: {properties:?}"
            );
            let permissions: Vec<String> = m
                .list(&glade, "permissions")
                .iter()
                .map(|p| m.text(p, "what"))
                .collect();
            assert_eq!(
                permissions,
                ["home", "network", "system"],
                "what the build asks for, each once"
            );
            let releases = m.list(&glade, "releases");
            assert_eq!(releases.len(), 2);
            assert_eq!(m.text(&releases[0], "version"), "3.40.0");
            assert_eq!(m.text(&releases[0], "notes"), "Faster loading & saving");
        }

        phase a_change_is_the_exact_signed_offer_and_runs_as_a_job;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            m.call("update", vec![Value::resource(&notes)]);
            assert_eq!(m.text(&notes, "job"), "job-1");
            assert_eq!(
                m.text(&notes, "progress"),
                "Updating Notes…",
                "the page says what the change is doing"
            );
            let page = dump(m.page(&notes).tree());
            assert!(
                page.contains("Updating Notes…"),
                "the wait names the app it is about: {page}"
            );
            let asked: serde_json::Value =
                serde_json::from_str(&m.engine.input_of("update")).unwrap();
            assert_eq!(asked["identity"], "so.tilo.notes");
            assert_eq!(asked["kind"], "tilo");
            assert_eq!(asked["version"], "0.2.0");
            assert_eq!(asked["root"], "aa", "the exact signed root");
            assert_eq!(asked["publisher"], "cc");
            // What the sources were asked is one read, then the change the workspace follows.
            m.ended("done", &done_words());
            assert_eq!(m.text(&notes, "job"), "", "the change ended");
            assert_eq!(m.text(&notes, "progress"), "", "the wait is over");
            assert_eq!(
                m.text(&notes, "notice"),
                "Done.",
                "the page says what the change came to, as the engine said it"
            );
            let page = dump(m.page(&notes).tree());
            assert!(
                page.contains("Done."),
                "the ending stands on the app's page: {page}"
            );
            assert!(
                m.engine.ops().contains(&"call:one".to_owned()),
                "the app's row is read again: {:?}",
                m.engine.ops()
            );
        }

        phase a_change_this_computer_cannot_stop_says_so;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            m.call("update", vec![Value::resource(&notes)]);
            *m.engine.unstoppable.borrow_mut() = true;
            m.call("cancel_change", vec![Value::resource(&notes)]);
            assert_eq!(m.text(&notes, "job"), "job-1", "the change keeps running");
            assert!(
                m.text(&notes, "failed")
                    .contains("can't be stopped here"),
                "the window says the change finishes anyway: {}",
                m.text(&notes, "failed")
            );

            // One this computer can stop says it is stopping, and ends when the device says.
            *m.engine.unstoppable.borrow_mut() = false;
            m.call("cancel_change", vec![Value::resource(&notes)]);
            assert_eq!(m.text(&notes, "progress"), "Cancelling…");
            m.ended("cancelled", &done_words());
            assert_eq!(m.text(&notes, "job"), "", "the change ended");
            assert_eq!(m.text(&notes, "progress"), "");
        }

        phase an_app_this_computer_cannot_run_is_refused_before_anything_starts;
        {
            let m = Market::new();
            m.read();
            m.call_root("read_flathub");
            let spotify = m.app("com.spotify.Client");
            let before = m.engine.ops().len();
            let refused = m.try_call("get", vec![Value::resource(&spotify)]);
            assert!(refused.is_err(), "the require refuses the change");
            assert_eq!(m.engine.ops().len(), before, "nothing reached the device");
        }

        phase an_uninstall_and_a_pin_are_the_workspace_s_own_actions;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            m.call("pin", vec![Value::resource(&notes)]);
            assert!(m.flag(&notes, "pinned"));
            assert!(m.engine.input_of("pin").contains("so.tilo.notes"));
            m.ended("done", &done_words());
            m.call("unpin", vec![Value::resource(&notes)]);
            assert!(!m.flag(&notes, "pinned"));
            m.ended("done", &done_words());
            m.call("remove", vec![Value::resource(&notes)]);
            assert!(m.engine.input_of("uninstall").contains("so.tilo.notes"));
        }

        phase blocking_a_person_s_choice_hides_the_app_and_reaches_the_shared_list;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            m.call("block_app", vec![Value::resource(&m.root), Value::resource(&notes)]);
            let blocks = m.list(&m.root, "blocks");
            assert_eq!(blocks.len(), 1, "the person's block is a record of theirs");
            assert_eq!(m.text(&blocks[0], "identity"), "so.tilo.notes");
            let asked: serde_json::Value =
                serde_json::from_str(&m.engine.input_of("block")).unwrap();
            assert_eq!(asked["identity"], "so.tilo.notes");
            assert_eq!(asked["blocked"], true);
            m.call("unblock_app", vec![Value::resource(&m.root), Value::resource(&notes)]);
            assert!(m.list(&m.root, "blocks").is_empty());
        }

        phase a_repository_is_browsed_and_its_apps_join_the_catalogue;
        {
            let m = Market::new();
            m.read();
            m.call_root("refresh_remotes");
            let remotes = m.remotes();
            assert_eq!(remotes.len(), 1);
            assert_eq!(m.text(&remotes[0], "name"), "flathub");
            let remote = remotes[0].clone();
            m.call("browse", vec![Value::resource(&m.root), Value::resource(&remote)]);
            assert_eq!(m.text(&m.root, "trouble"), "", "browsing said why it failed");
            let editor = m.app("org.example.Editor");
            assert_eq!(m.text(&editor, "origin"), "remote");
            assert_eq!(m.text(&editor, "registry"), "flathub");
            assert!(m.flag(&remote, "loaded"));
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&m.engine.input_of("browse")).unwrap()
                    ["name"],
                "flathub"
            );
        }

        phase a_handed_package_is_reviewed_and_installed_only_after_it;
        {
            let m = Market::new();
            // Files offering the app for a `.tapp` is the Store's own `opens`: the action it names
            // is the one a shell runs with the file, never a second entry point.
            let opening = tilolang_tilo::meta::action_opening(
                m.app.meta(),
                Some("local.tapp"),
                "application/vnd.tilo.package",
            )
            .expect("the Store opens a .tapp");
            assert_eq!(opening.name, "import_package");
            let file = Value::file(FileValue::new("local.tapp", "application/vnd.tilo.package", 10, "h1"));
            m.call("import_package", vec![Value::resource(&m.root), file]);
            assert_eq!(m.text(&m.root, "reviewed_app"), "so.tilo.local");
            assert_eq!(m.text(&m.root, "reviewed_root"), "ee");
            assert_eq!(
                m.text(&m.root, "status"),
                "",
                "the review is said on the package's page, never as what the sources' read came to"
            );
            m.call_root("install_reviewed");
            let changing = dump(m.page(&m.app("so.tilo.local")).tree());
            assert!(!changing.contains("Install reviewed package"), "{changing}");
            assert!(changing.contains("Stop"), "{changing}");
            let asked: serde_json::Value =
                serde_json::from_str(&m.engine.input_of("install")).unwrap();
            assert_eq!(asked["kind"], "local");
            assert_eq!(asked["root"], "ee", "the reviewed root, never a new one");
            assert!(asked["file"].as_str().is_some_and(|file| !file.is_empty()));
            // The workspace refuses it: the review stays, says why in the person's words, and
            // installs the same file again on the next press.
            m.ended(
                "failed",
                &serde_json::json!({
                    "why": "not_permitted: this workspace's permissions don't let you do this here"
                }),
            );
            let local = m.app("so.tilo.local");
            assert_eq!(
                m.text(&local, "failed"),
                "Your permissions in this workspace don't allow this. One of its owners can do it."
            );
            assert_eq!(
                m.text(&m.root, "reviewed_app"),
                "so.tilo.local",
                "a failed install keeps its review"
            );
            assert!(!m.engine.ops().contains(&"call:one".to_owned()),
                "a local package has no catalogue row to read over the refusal");
            let page = m.page(&local);
            assert!(
                of_kind(page.tree(), "ui.Button").into_iter().any(|button| {
                    button.props.get("label").and_then(Value::as_text)
                        == Some("Install reviewed package")
                }),
                "the review offers the install again: {}",
                dump(page.tree())
            );
            m.call_root("install_reviewed");
            let starts = m
                .engine
                .ops()
                .iter()
                .filter(|op| *op == "start:install")
                .count();
            assert_eq!(starts, 2, "the second press installs the same reviewed file");
            m.ended("done", &done_words());
            assert_eq!(
                m.text(&m.root, "reviewed_app"),
                "",
                "an installed package's review is done"
            );
            // A failure an earlier try left is no word on a new review of the file.
            let file = Value::file(FileValue::new(
                "local.tapp",
                "application/vnd.tilo.package",
                10,
                "h1",
            ));
            m.call("import_package", vec![Value::resource(&m.root), file.clone()]);
            m.call_root("install_reviewed");
            m.ended(
                "failed",
                &serde_json::json!({ "why": "unknown_action: no such action is offered" }),
            );
            assert_eq!(
                m.text(&local, "failed"),
                "This workspace doesn't offer this change to you here.",
                "the refusal is said in the person's words, never by its code"
            );
            m.call("import_package", vec![Value::resource(&m.root), file]);
            assert_eq!(m.text(&local, "failed"), "", "a new review starts clean");
        }

        phase a_package_from_an_unverified_publisher_is_reviewed_and_installed_the_same_way;
        {
            let m = Market::new();
            *m.engine.unverified.borrow_mut() = true;
            let listing = NOTES.replace("so.tilo.notes", "so.tilo.local");
            m.call("absorb_text", vec![Value::resource(&m.root), Value::text(listing.clone())]);
            let file = Value::file(FileValue::new("local.tapp", "application/vnd.tilo.package", 10, "h1"));
            m.call("import_package", vec![Value::resource(&m.root), file]);
            let local = m.app("so.tilo.local");
            assert_eq!(m.text(&local, "trust"), "unverified");
            assert_eq!(m.text(&local, "key"), "ab12 cd34 ef56 7890");
            assert_eq!(m.text(&local, "description"), "", "no stale listing for this file");
            assert_eq!(m.text(&local, "digest"), "");
            m.call("read_details", vec![Value::resource(&local)]);
            let page = dump(m.page(&local).tree());
            let warning = page.find("Unverified publisher").expect("package warning");
            let access = page.find("What it can do").expect("package permissions");
            let (before_install, after) = page.split_once("Install reviewed package").expect("review action");
            assert!(warning < access && access < before_install.len(), "{page}");
            assert_eq!(page.matches("ab12 cd34 ef56 7890").count(), 1, "{page}");
            assert!(before_install.contains("ab12 cd34 ef56 7890"), "{page}");
            assert!(after.contains("Block app"), "{page}");
            assert!(!page.contains("Package verified"), "{page}");
            assert_eq!(m.engine.ops(), ["call:review"], "the file supplies its own details");

            // A catalogue read finishing after the open cannot replace the file's warning.
            m.call("absorb_text", vec![Value::resource(&m.root), Value::text(listing)]);
            assert_eq!(m.text(&local, "trust"), "unverified");
            assert_eq!(m.text(&local, "key"), "ab12 cd34 ef56 7890");
            // A stale card cannot stand in for what this exact file still says on the press.
            let reviewed: serde_json::Value = serde_json::from_str(&review(true)).unwrap();
            let original = reviewed["item"].as_str().unwrap();
            for field in ["name", "origin", "publisher", "key", "digest", "available", "trust"] {
                let mut stale: serde_json::Value = serde_json::from_str(original).unwrap();
                stale[field] = "changed".into();
                m.call("absorb_text", vec![Value::resource(&m.root), Value::text(stale.to_string())]);
                if field == "trust" {
                    assert!(!dump(m.page(&local).tree()).contains("Package verified"));
                }
                m.call_root("install_reviewed");
                assert!(!m.engine.ops().contains(&"start:install".to_owned()), "{field}");
                m.call("absorb_text", vec![Value::resource(&m.root), Value::text(original)]);
            }
            m.call("block_app", vec![Value::resource(&m.root), Value::resource(&local)]);
            assert!(!dump(m.page(&local).tree()).contains("Install reviewed package"));
            assert!(m.try_call("install_reviewed", vec![Value::resource(&m.root)]).is_err());
            assert!(!m.engine.ops().contains(&"start:install".to_owned()));
            m.call("unblock_app", vec![Value::resource(&m.root), Value::resource(&local)]);
            // One press installs the package the card names, as any reviewed package.
            m.call_root("install_reviewed");
            let asked: serde_json::Value =
                serde_json::from_str(&m.engine.input_of("install")).unwrap();
            assert_eq!(asked["kind"], "local");
            assert_eq!(asked["root"], "ee");
            assert_eq!(asked["identity"], "so.tilo.local");
        }

        phase a_flatpak_reference_is_opened_not_verified_as_a_package;
        {
            let m = Market::new();
            let file = Value::file(FileValue::new(
                "app.flatpakref",
                "application/vnd.flatpak.ref",
                10,
                "h2",
            ));
            m.call("import_package", vec![Value::resource(&m.root), file]);
            let asked = m.engine.ops();
            assert!(
                asked.iter().any(|op| op == "call:reference"),
                "the reference reaches the repository's own read: {asked:?}"
            );
            assert!(
                !asked.iter().any(|op| op == "call:review"),
                "a reference is never verified as a package: {asked:?}"
            );
        }

        phase a_report_is_a_draft_the_registry_answers_and_evidence_is_a_file;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            let report = returned_ref(m.call(
                "draft_report",
                vec![Value::resource(&m.root), Value::resource(&notes)],
            ));
            assert_eq!(m.text(&report, "status"), "Not submitted");
            m.call("prepare_report", vec![Value::resource(&m.root), Value::resource(&report), Value::Bool(false)]);
            assert!(
                m.text(&report, "operation").contains("file_report"),
                "the registry's exact operation is kept"
            );
            m.call(
                "record_moderation_case",
                vec![
                    Value::resource(&m.root),
                    Value::text("so.tilo.notes"),
                    Value::text("case-1"),
                    Value::text("Quarantined"),
                ],
            );
            assert_eq!(m.text(&report, "case"), "case-1");
            assert_eq!(m.text(&report, "status"), "Quarantined");
            m.call(
                "refresh_status",
                vec![Value::resource(&m.root), Value::resource(&report)],
            );
            assert_eq!(m.text(&report, "status"), "Quarantined");
            // The evidence a person saves is the report's own fields.
            let file = match m.call("report_file", vec![Value::resource(&report)]) {
                InvokeOutcome::Done(Value::File(file)) => (*file).clone(),
                other => panic!("the evidence is a file: {other:?}"),
            };
            assert_eq!(file.name, "so.tilo.notes-report.json");
        }

        phase the_window_lists_the_catalogue_and_an_app_s_page_shows_its_facts;
        {
            let m = Market::new();
            m.read();
            m.call_root("read_flathub");
            let window = m.window();
            let tree = window.tree();
            assert!(
                of_kind(tree, "ui.NavShell").len() == 1,
                "the catalogue is a window: {}",
                dump(tree)
            );
            assert_eq!(of_kind(tree, "ui.SearchButton").len(), 1, "{}", dump(tree));
            let titles = rows(tree);
            assert!(titles.contains(&"Notes".to_owned()), "{titles:?}");
            assert!(titles.contains(&"Glade".to_owned()), "a Flathub app is listed: {titles:?}");
            // An app this computer cannot run is found by search, never listed among apps.
            assert!(!titles.contains(&"Spotify".to_owned()), "{titles:?}");
            assert!(!titles.contains(&"Notes, elsewhere".to_owned()), "{titles:?}");
            let notes = m.app("so.tilo.notes");
            m.call("show_details", vec![Value::resource(&notes)]);
            let page = m.page(&notes);
            let tree = page.tree();
            assert!(
                of_kind(tree, "ui.ObjectHeader").iter().any(|header| {
                    header.props.get("title").and_then(Value::as_text) == Some("Notes")
                }),
                "the page names the app: {}",
                dump(tree)
            );
            assert!(
                of_kind(tree, "ui.Fact").iter().any(|fact| {
                    fact.props
                        .get("text")
                        .and_then(Value::as_text)
                        .is_some_and(|text| text.contains("0.2.0"))
                }),
                "the page says the version: {}",
                dump(tree)
            );
            let properties: Vec<(String, String)> = of_kind(tree, "ui.Property")
                .iter()
                .filter_map(|property| {
                    let label = property.props.get("label").and_then(Value::as_text)?;
                    let value = property.props.get("value").and_then(Value::as_text)?;
                    Some((label.to_owned(), value.to_owned()))
                })
                .collect();
            assert!(
                properties
                    .iter()
                    .any(|(label, value)| label == "Download size" && value == "44 MB"),
                "the page says the bytes it downloads: {properties:?}"
            );
            assert!(
                properties
                    .iter()
                    .any(|(label, value)| label == "Supported languages" && value == "de, en"),
                "the page says the languages its source lists: {properties:?}"
            );
            assert!(
                of_kind(tree, "ui.Button").iter().any(|button| {
                    button.props.get("label").and_then(Value::as_text) == Some("Update")
                }),
                "the one action it offers now: {}",
                dump(tree)
            );
            assert!(
                of_kind(tree, "ui.Image").iter().any(|image| {
                    image.props.get("src").and_then(Value::as_text)
                        == Some("https://artwork.invalid/one.png")
                }),
                "the screenshot its source published: {}",
                dump(tree)
            );
        }


        phase choosing_a_category_narrows_the_catalogue;
        {
            let m = Market::new();
            m.read();
            let mut window = m.window();
            let category = of_kind(window.tree(), "ui.NavItem")
                .into_iter()
                .find(|item| {
                    item.props.get("label").and_then(Value::as_text) == Some("Productivity")
                })
                .expect("the sidebar lists the catalogue's categories")
                .key
                .clone();
            window.fire(&category, "select").unwrap();
            window.poll_patches().unwrap();
            let shell = of_kind(window.tree(), "ui.NavShell")
                .into_iter()
                .next()
                .expect("a window");
            assert_eq!(
                shell.props.get("overview_title").and_then(Value::as_text),
                Some("Productivity"),
                "the window names the category it shows: {}",
                dump(window.tree())
            );
            let titles = rows(window.tree());
            assert_eq!(titles, ["Notes"], "only that category's apps: {titles:?}");
        }

        phase the_installed_place_names_how_many_and_what_they_take;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            m.call("show_details", vec![Value::resource(&notes)]);
            let mut window = m.window();
            let place = of_kind(window.tree(), "ui.NavItem")
                .into_iter()
                .find(|item| {
                    item.props.get("label").and_then(Value::as_text) == Some("On this device")
                })
                .expect("the sidebar lists the apps on this device")
                .key
                .clone();
            window.fire(&place, "select").unwrap();
            window.poll_patches().unwrap();
            let words = dump(window.tree());
            assert!(
                words.contains("1 installed, 12.5 MB in all"),
                "the place names its apps and what they take: {words}"
            );
        }

        phase updating_everything_asks_for_each_app_s_own_offer;
        {
            let m = Market::new();
            m.read();
            m.call_root("refresh_remotes");
            let remote = m.remotes()[0].clone();
            m.call("browse", vec![Value::resource(&m.root), Value::resource(&remote)]);
            assert_eq!(m.text(&m.app("org.example.Editor"), "installed"), "");
            m.call_root("update_all");
            let asked: serde_json::Value =
                serde_json::from_str(&m.engine.input_of("update-all")).unwrap();
            let list = asked["list"].as_array().expect("a list of changes");
            assert_eq!(list.len(), 1, "only the app with a newer version");
            assert_eq!(list[0]["identity"], "so.tilo.notes");
            assert_eq!(list[0]["version"], "0.2.0");
        }

        phase another_computer_s_flatpaks_are_got_where_flathub_has_them;
        {
            let m = Market::new();
            m.read();
            let ids = ["org.gnome.Glade", "com.spotify.Client", "org.example.Gone"];
            let outcome = m.call(
                "get_flatpaks",
                vec![
                    Value::resource(&m.root),
                    Value::List(ids.iter().map(|id| Value::text(*id)).collect()),
                ],
            );
            let InvokeOutcome::Done(Value::List(missing)) = outcome else {
                panic!("the ids it has no app of: {outcome:?}");
            };
            let missing: Vec<&str> = missing.iter().filter_map(Value::as_text).collect();
            assert_eq!(
                missing,
                ["com.spotify.Client", "org.example.Gone"],
                "one this computer cannot run and one Flathub does not offer"
            );
            let glade = m.app("org.gnome.Glade");
            assert_eq!(m.text(&glade, "job"), "job-1", "Glade is got as Get gets it");
            let asked: serde_json::Value =
                serde_json::from_str(&m.engine.input_of("install")).unwrap();
            assert_eq!(asked["identity"], "org.gnome.Glade");
        }

        phase a_runtime_is_reviewed_from_its_exact_signed_offer;
        {
            let m = Market::new();
            let runtime = match m.call(
                "review_runtime",
                vec![Value::resource(&m.root), Value::text("tilo-runtime/2026.07")],
            ) {
                InvokeOutcome::Done(Value::Opt(Some(value))) => match *value {
                    Value::Ref(r) => std::rc::Rc::unwrap_or_clone(r.target),
                    other => panic!("the reviewed runtime is a record: {other:?}"),
                },
                other => panic!("the reviewed runtime is an app: {other:?}"),
            };
            assert_eq!(m.text(&runtime, "identity"), "so.tilo.notes");
            assert!(
                serde_json::from_str::<serde_json::Value>(&m.engine.input_of("runtime")).unwrap()
                    ["runtime"]
                    == "tilo-runtime/2026.07"
            );
        }

        phase a_report_has_a_page_its_person_fills_in;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            let report = returned_ref(m.call(
                "draft_report",
                vec![Value::resource(&m.root), Value::resource(&notes)],
            ));
            let mut window = m
                .rt
                .open_view(&me(), &m.app.view("report_page"), vec![Value::resource(&report)])
                .unwrap();
            window.set_lazy_rows(false).unwrap();
            let tree = window.tree();
            assert!(
                of_kind(tree, "ui.Badge").iter().any(|badge| {
                    badge.props.get("text").and_then(Value::as_text) == Some("Not submitted")
                }),
                "the page says where the report stands: {}",
                dump(tree)
            );
            let buttons = of_kind(tree, "ui.Button")
                .iter()
                .filter_map(|button| button.props.get("label").and_then(Value::as_text))
                .collect::<Vec<_>>();
            assert!(buttons.contains(&"Submit report"), "{buttons:?}");
            assert!(buttons.contains(&"Export evidence"), "{buttons:?}");
        }

        phase the_window_says_why_the_sources_could_not_be_read;
        {
            let m = Market::new();
            *m.engine.unreachable.borrow_mut() = true;
            m.call_root("refresh");
            m.ended("done", &done_words());
            assert_eq!(m.text(&m.root, "trouble"), "the sources are unreachable");
            let window = m.window();
            let tree = window.tree();
            let read = of_kind(tree, "ui.Banner")
                .into_iter()
                .find(|b| {
                    b.props.get("title").and_then(Value::as_text)
                        == Some("Could not read the sources")
                })
                .unwrap_or_else(|| panic!("the read says why: {}", dump(tree)));
            assert_eq!(
                read.props.get("message").and_then(Value::as_text),
                Some("the sources are unreachable")
            );
        }

        phase an_unavailable_workspace_is_not_an_empty_catalogue;
        {
            let m = Market::new();
            m.call_root("refresh");
            m.ended("failed", &serde_json::json!({ "why": "unknown_action: no such action is offered" }));
            let window = m.window();
            let tree = window.tree();
            assert!(
                of_kind(tree, "ui.Banner").iter().any(|banner| {
                    banner.props.get("message").and_then(Value::as_text)
                        .is_some_and(|message| message.contains("unavailable in this workspace"))
                }),
                "the person sees why apps are missing: {}",
                dump(tree)
            );
            assert!(of_kind(tree, "ui.EmptyState").is_empty(), "{}", dump(tree));
        }

        phase a_person_reads_the_sources_again_from_the_banner_that_says_they_failed;
        {
            let m = Market::new();
            *m.engine.unreachable.borrow_mut() = true;
            m.call_root("refresh");
            m.ended("done", &done_words());
            assert_eq!(m.text(&m.root, "trouble"), "the sources are unreachable");
            let window = m.window();
            let banner = of_kind(window.tree(), "ui.Banner")
                .into_iter()
                .find(|b| {
                    b.props.get("title").and_then(Value::as_text)
                        == Some("Could not read the sources")
                })
                .unwrap_or_else(|| panic!("the failed read is said: {}", dump(window.tree())));
            assert_eq!(
                banner.props.get("action").and_then(Value::as_text),
                Some("Refresh apps"),
                "the banner names what pressing it does"
            );
            let retry = banner.key.clone();
            *m.engine.unreachable.borrow_mut() = false;
            window.fire(&retry, "act").expect("the banner's action runs");
            assert_eq!(
                m.engine
                    .ops()
                    .iter()
                    .filter(|op| *op == "start:catalogue")
                    .count(),
                2,
                "the press read the sources again: {:?}",
                m.engine.ops()
            );
            assert_eq!(m.text(&m.root, "trouble"), "", "the failure clears as it reads again");
            m.ended("done", &done_words());
            let window = m.window();
            let tree = window.tree();
            assert!(
                of_kind(tree, "ui.Banner").iter().all(|b| {
                    b.props.get("title").and_then(Value::as_text)
                        != Some("Could not read the sources")
                }),
                "the banner leaves once the read works: {}",
                dump(tree)
            );
        }

        phase a_source_that_failed_alone_is_named_where_its_apps_are_missing;
        {
            let m = Market::new();
            *m.engine.missing.borrow_mut() = vec!["Tilo main".to_owned()];
            m.read();
            assert_eq!(m.text(&m.root, "trouble"), "", "the read itself finished");
            let window = m.window();
            let tree = window.tree();
            assert!(
                of_kind(tree, "ui.Banner")
                    .iter()
                    .all(|b| b.props.get("title").and_then(Value::as_text)
                        != Some("Could not read the sources")),
                "one source's failure is no failed read: {}",
                dump(tree)
            );
            let said: Vec<String> = of_kind(tree, "ui.Text")
                .iter()
                .filter_map(|t| t.props.get("value").and_then(Value::as_text))
                .map(str::to_owned)
                .collect();
            assert!(
                said.iter()
                    .any(|t| t.starts_with("Tilo main did not answer")),
                "the source is named beside its apps: {said:?}"
            );
        }

        phase flathub_failing_is_said_beside_the_catalogue;
        {
            let m = Market::new();
            *m.flathub.offline.borrow_mut() = true;
            m.read();
            let mut window = m.window();
            let item = of_kind(window.tree(), "ui.NavItem")
                .into_iter()
                .find(|item| item.props.get("label").and_then(Value::as_text) == Some("Flathub"))
                .expect("the sidebar offers Flathub")
                .key.clone();
            window.fire(&item, "select").unwrap();
            window.poll_patches().unwrap();

            assert_eq!(m.text(&m.root, "trouble"), "", "the read itself finished");
            assert!(
                m.text(&m.root, "flathub_trouble").starts_with("Flathub did not answer"),
                "{}",
                m.text(&m.root, "flathub_trouble")
            );
            let tree = window.tree();
            let flathub = of_kind(tree, "ui.Banner")
                .into_iter()
                .find(|b| {
                    b.props.get("title").and_then(Value::as_text)
                        == Some("Flathub could not be read")
                })
                .unwrap_or_else(|| panic!("Flathub says it could not be read: {}", dump(tree)));
            assert!(
                flathub
                    .props
                    .get("message")
                    .and_then(Value::as_text)
                    .is_some_and(|m| m.starts_with("Flathub did not answer"))
            );
            let retry = of_kind(tree, "ui.Button")
                .into_iter()
                .find(|button| button.props.get("label").and_then(Value::as_text) == Some("Try again"))
                .expect("a failed page can be retried")
                .key.clone();
            *m.flathub.offline.borrow_mut() = false;
            window.fire(&retry, "press").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(rows(window.tree()), ["Glade"]);
            assert_eq!(m.text(&m.root, "flathub_trouble"), "");
            assert!(!of_kind(window.tree(), "ui.Button").iter().any(|b| b.props.get("label").and_then(Value::as_text) == Some("More from Flathub")));
            let requests = m.flathub.asked.borrow().len();
            m.call_root("read_flathub");
            assert_eq!(m.flathub.asked.borrow().len(), requests, "already on the last page");
            let updates = of_kind(window.tree(), "ui.NavItem")
                .into_iter()
                .find(|item| item.props.get("label").and_then(Value::as_text) == Some("Updates"))
                .expect("updates are still available")
                .key.clone();
            window.fire(&updates, "select").unwrap();
            window.poll_patches().unwrap();
            assert_eq!(rows(window.tree()), ["Notes"]);
        }

        phase a_report_that_did_not_leave_stays_a_draft;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            let report = returned_ref(m.call(
                "draft_report",
                vec![Value::resource(&m.root), Value::resource(&notes)],
            ));
            m.call(
                "prepare_report",
                vec![
                    Value::resource(&m.root),
                    Value::resource(&report),
                    Value::Bool(false),
                ],
            );
            // The device cannot sign this send yet: the draft must not claim it went.
            m.call("submit_report", vec![Value::resource(&report)]);
            assert_eq!(
                m.text(&report, "status"),
                "Not submitted",
                "a report that was not sent stays a draft"
            );
            let why = m.text(&m.root, "command_trouble");
            assert!(
                !why.is_empty(),
                "the Store says why the send did not start"
            );
            let page = m
                .rt
                .open_view(
                    &me(),
                    &m.app.view("report_page"),
                    vec![Value::resource(&report)],
                )
                .unwrap();
            assert!(
                of_kind(page.tree(), "ui.Banner")
                    .iter()
                    .any(|b| b.props.get("title").and_then(Value::as_text)
                        == Some("Could not carry that out")),
                "the report's page says it: {}",
                dump(page.tree())
            );
        }

        phase a_change_that_failed_says_so_on_the_app;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            m.call("get", vec![Value::resource(&notes)]);
            m.ended("failed", &serde_json::json!({ "why": "The download stopped." }));
            assert_eq!(m.text(&notes, "failed"), "The download stopped.");
            assert_eq!(
                m.text(&m.root, "trouble"),
                "",
                "an app's change is no failed source read"
            );
            let window = m.window();
            let tree = window.tree();
            let row = of_kind(tree, "ui.ListRow")
                .into_iter()
                .find(|r| r.props.get("title").and_then(Value::as_text) == Some("Notes"))
                .unwrap_or_else(|| panic!("Notes is listed: {}", dump(tree)));
            assert_eq!(
                row.props.get("meta").and_then(Value::as_text),
                Some("Could not finish"),
                "the row says its change failed"
            );
            let page = m.page(&notes);
            let banner = of_kind(page.tree(), "ui.Banner")
                .into_iter()
                .find(|b| {
                    b.props.get("title").and_then(Value::as_text) == Some("Could not finish")
                })
                .unwrap_or_else(|| panic!("the page says why: {}", dump(page.tree())));
            assert_eq!(
                banner.props.get("message").and_then(Value::as_text),
                Some("The download stopped.")
            );
        }

        phase a_change_tilo_restarted_during_says_so_and_runs_again;
        {
            let m = Market::new();
            m.read();
            let notes = m.app("so.tilo.notes");
            m.call("get", vec![Value::resource(&notes)]);
            assert_eq!(m.text(&notes, "job"), "job-1");
            // Until the device's record of the job is read, the change runs: nothing says it ended.
            let page = m.page(&notes);
            assert_eq!(
                of_kind(page.tree(), "ui.ProgressBar").len(),
                1,
                "the wait stands while the job is read: {}",
                dump(page.tree())
            );
            assert!(of_kind(page.tree(), "ui.Banner").iter().all(|b| {
                b.props.get("title").and_then(Value::as_text) != Some("Could not finish")
            }));

            // Tilo restarts while it runs: the device holds no record of the job any more, so its
            // end never reaches the Store, and the job reads failed, saying why.
            *m.engine.lost.borrow_mut() = true;
            m.rt.set_job("job-1", &lost_job("job-1"));
            let page = m.page(&notes);
            let banner = of_kind(page.tree(), "ui.Banner")
                .into_iter()
                .find(|b| {
                    b.props.get("title").and_then(Value::as_text) == Some("Could not finish")
                })
                .unwrap_or_else(|| panic!("the page says the change was lost: {}", dump(page.tree())));
            assert_eq!(
                banner.props.get("message").and_then(Value::as_text),
                Some("Tilo restarted before it finished")
            );
            assert!(
                of_kind(page.tree(), "ui.ProgressBar").is_empty(),
                "no wait for an end that never comes: {}",
                dump(page.tree())
            );
            let window = m.window();
            let row = of_kind(window.tree(), "ui.ListRow")
                .into_iter()
                .find(|r| r.props.get("title").and_then(Value::as_text) == Some("Notes"))
                .unwrap_or_else(|| panic!("Notes is listed: {}", dump(window.tree())));
            assert_eq!(
                row.props.get("meta").and_then(Value::as_text),
                Some("Could not finish")
            );

            // The person asks again: the change starts anew rather than waiting on the lost one.
            let installs = || {
                m.engine
                    .ops()
                    .iter()
                    .filter(|op| op.starts_with("start:"))
                    .count()
            };
            let before = installs();
            m.call("get", vec![Value::resource(&notes)]);
            assert_eq!(installs(), before + 1, "{:?}", m.engine.ops());
            assert_eq!(m.text(&notes, "failed"), "");
        }

        phase a_workspace_app_no_source_offers_says_why_it_waits;
        {
            let m = Market::new();
            m.read();
            let reason = "No app source offers it yet, and this computer has no copy of it.";
            let apps = serde_json::json!({"installed": [
                {"key": "so.tilo.notes", "name": "Notes", "icon": "file-text",
                 "category": "", "pending": reason},
                {"key": "so.tilo.files", "name": "Files", "icon": "folder",
                 "category": "", "pending": reason}
            ], "refused": ""}).to_string();
            m.rt.set_reading(
                &ResourceRef::parse_id("session:apps", "so.tilo.device#Apps").unwrap(),
                &apps,
            ).expect("the apps reading is set");
            let window = m.window();
            let tree = window.tree();
            let row = of_kind(tree, "ui.ListRow").into_iter()
                .find(|r| r.props.get("title").and_then(Value::as_text) == Some("Notes"))
                .unwrap_or_else(|| panic!("the waiting app stands: {}", dump(tree)));
            // Every app waits for the same reason, so it is said once above them, not on each row.
            let said = of_kind(tree, "ui.Text").into_iter()
                .filter(|t| t.props.get("value").and_then(Value::as_text) == Some(reason))
                .count();
            assert_eq!(said, 1, "why they wait is said once: {}", dump(tree));
            assert_ne!(row.props.get("secondary").and_then(Value::as_text), Some(reason),
                "the row does not repeat it");
        }
    }
}
