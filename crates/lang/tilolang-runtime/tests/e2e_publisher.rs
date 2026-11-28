//! The App Publisher (`apps/tl/publisher/app.tl`) end to end: this computer's key read, made and
//! copied out, the proof line and where it goes, the application the registry is asked for and
//! the answer kept, and the window that shows all of it. The device's engine is a fake, so no
//! test reaches a real secret store or a real registry.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::common::*;
    use tilolang_runtime::host_work::{EngineHost, JobHandlers};
    use tilolang_runtime::{
        AmStore, InvokeOutcome, ResourceRef, Runtime, UiNode, Value, ViewInstance,
    };

    const SOURCE: &str = include_str!("../../../../apps/tl/publisher/app.tl");

    /// This computer's key, as the engine answers it.
    const NO_KEY: &str = r#"{"state":"missing","public":""}"#;
    const A_KEY: &str = r#"{"state":"present","public":"a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"}"#;
    const UNREADABLE: &str = r#"{"state":"unreadable","public":""}"#;
    const A_KEY_FILE: &str = r#"{"text":"{\"secret_key_hex\":\"9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f\"}"}"#;

    /// The public key `A_KEY` names, and the proof line it makes.
    const PUBLIC: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
    const PROOF: &str =
        "tilo-publisher=a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

    /// The device's engine, as the app asks it: the key this machine holds, the jobs started and
    /// how the next status answers.
    #[derive(Clone, Default)]
    struct Engine {
        calls: Rc<RefCell<Vec<(String, String)>>>,
        started: Rc<RefCell<Vec<(String, String)>>>,
        cancelled: Rc<RefCell<Vec<String>>>,
        /// What `key-state` and `create` answer.
        key: Rc<RefCell<String>>,
        /// What `key-file` answers.
        key_file: Rc<RefCell<String>>,
        /// What the next `status` answers; nothing while a job still runs.
        status: Rc<RefCell<String>>,
        /// What each start named to run when its job ends.
        handlers: Rc<RefCell<Vec<JobHandlers>>>,
        /// Every key-file ask, and the signature asks.
        next: Rc<RefCell<u32>>,
        /// What the device refuses to do, by op, as its own key store answers when it will not.
        refusals: Rc<RefCell<std::collections::BTreeMap<String, String>>>,
    }

    impl Engine {
        fn new() -> Self {
            Self {
                key: Rc::new(RefCell::new(NO_KEY.to_owned())),
                key_file: Rc::new(RefCell::new(A_KEY_FILE.to_owned())),
                ..Self::default()
            }
        }

        fn asks(&self) -> Vec<(String, String)> {
            self.calls.borrow().clone()
        }

        fn jobs(&self) -> Vec<(String, String)> {
            self.started.borrow().clone()
        }

        fn set_key(&self, answer: &str) {
            *self.key.borrow_mut() = answer.to_owned();
        }

        fn set_status(&self, answer: &str) {
            *self.status.borrow_mut() = answer.to_owned();
        }

        /// Refuses `op` with `why`, as this device's key store or registry does when it cannot.
        fn refuse(&self, op: &str, why: &str) {
            self.refusals
                .borrow_mut()
                .insert(op.to_owned(), why.to_owned());
        }
    }

    impl EngineHost for Engine {
        fn call(&self, _app: &str, op: &str, input: &str) -> Result<String, String> {
            self.calls
                .borrow_mut()
                .push((op.to_owned(), input.to_owned()));
            if let Some(why) = self.refusals.borrow().get(op) {
                return Err(why.clone());
            }
            match op {
                "key-state" | "create" => Ok(self.key.borrow().clone()),
                "key-file" => Ok(self.key_file.borrow().clone()),
                other => Err(format!("`{other}` is no op this device answers now")),
            }
        }

        fn start(
            &self,
            _app: &str,
            op: &str,
            input: &str,
            handlers: &JobHandlers,
        ) -> Result<String, String> {
            self.started
                .borrow_mut()
                .push((op.to_owned(), input.to_owned()));
            if let Some(why) = self.refusals.borrow().get(op) {
                return Err(why.clone());
            }
            let mut next = self.next.borrow_mut();
            *next = next.saturating_add(1);
            let id = format!("{op}-{next}");
            self.handlers.borrow_mut().push(handlers.clone());
            Ok(id)
        }

        fn job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
            let said = || -> Result<String, String> {
                let answer = self.status.borrow().clone();
                if answer.is_empty() {
                    return Ok(r#"{"state":"running","summary":"","error":""}"#.to_owned());
                }
                if !job.starts_with("apply-") && !job.starts_with("status-") {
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
            true
        }
    }

    /// The app on a machine: its window, its engine, its clipboard and its store.
    struct Publisher {
        rt: Runtime,
        app: App,
        root: ResourceRef,
        engine: Engine,
        selection: Clipboard,
        device: Files,
        /// This machine's clock, which a test moves between checks.
        clock: Rc<RefCell<String>>,
    }

    impl Publisher {
        fn new() -> Self {
            let app = App::compile(SOURCE, &[]);
            let authority = TestAuthority::new();
            let rt = Runtime::new(AmStore::new(), authority.clone()).unwrap();
            let clock = Rc::new(RefCell::new("2026-06-30T08:05:00Z".to_owned()));
            let ticking = Rc::clone(&clock);
            rt.set_clock(move || ticking.borrow().clone());
            let engine = Engine::new();
            rt.set_engine(engine.clone());
            let selection = Clipboard::default();
            rt.set_clipboard(selection.clone());
            let device = Files::default();
            rt.set_blobs(device.clone());
            authority.trust(&app.load(&rt));
            // A copy, or applying a namespace at the registry, reaches outside Tilo, which the
            // policy allows for the app it is written in: the person's press of it.
            for action in [
                "copy_proof",
                "copy_secret",
                "export_key",
                "apply_for_namespaces",
            ] {
                authority.grant_outside(&app.action(action));
            }
            let root = rt.create_root("Publisher").unwrap();
            Self {
                rt,
                app,
                root,
                engine,
                selection,
                device,
                clock,
            }
        }

        /// Moves this machine's clock a minute on, as a second check later does.
        fn a_minute_later(&self) {
            *self.clock.borrow_mut() = "2026-06-30T08:06:00Z".to_owned();
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .unwrap_or_else(|error| panic!("{action}: {error:?}"))
        }

        fn done(&self, action: &str, args: Vec<Value>) -> Value {
            match self.call(action, args) {
                InvokeOutcome::Done(value) => value,
                other => panic!("{action}: {other:?}"),
            }
        }

        /// Invokes `action` and answers why it refused, as `require` does.
        fn refused(&self, action: &str) -> String {
            let id = self.app.action(action);
            match self
                .rt
                .invoke_action(&me(), (id.as_str(), vec![Value::resource(&self.root)]))
            {
                Err(error) => format!("{error:?}"),
                Ok(other) => panic!("{action} was expected to refuse: {other:?}"),
            }
        }

        fn act(&self, action: &str) {
            self.call(action, vec![Value::resource(&self.root)]);
        }

        /// The registry call the device started last ended, as its next `status` says: the
        /// handler the start named, filled with the job, invoked as the person who started it.
        fn end(&self) {
            let said = self.engine.status.borrow().clone();
            let detail: serde_json::Value =
                serde_json::from_str(&said).expect("the status is JSON");
            let state = detail["state"].as_str().expect("a state");
            let record = serde_json::json!({
                "id": "job-1", "op": "apply", "state": state, "detail": detail,
            });
            let kept = self
                .engine
                .handlers
                .borrow()
                .last()
                .cloned()
                .expect("the device started a job");
            let call = self
                .rt
                .job_call(&kept.done.expect("the start named done:"), &record)
                .unwrap();
            self.rt.invoke_action(&me(), call).unwrap();
        }

        fn text(&self, field: &str) -> String {
            match self.rt.read(&self.root, field).unwrap() {
                Value::Text(text) => text,
                other => panic!("{field} is text, not {other:?}"),
            }
        }

        fn window(&self) -> ViewInstance {
            let mut window = self
                .rt
                .open_view(
                    &me(),
                    &self.app.view("publisher_window"),
                    vec![Value::resource(&self.root)],
                )
                .unwrap_or_else(|e| panic!("publisher_window: {e}"));
            window.set_lazy_rows(false).unwrap();
            window
        }

        /// Types `text` into the window's field that says `placeholder`, as a person does.
        fn type_into(window: &ViewInstance, placeholder: &str, text: &str) {
            let input = of_kind(window.tree(), "ui.TextInput")
                .into_iter()
                .find(|node| prop(node, "placeholder") == placeholder)
                .unwrap_or_else(|| panic!("the field {placeholder:?}"));
            window.edit(&input.key, &Value::text(text)).unwrap();
        }

        /// The proof lines the window shows under "Where to publish the proof".
        fn places(window: &ViewInstance) -> Vec<String> {
            of_kind(window.tree(), "ui.Property")
                .into_iter()
                .filter(|node| prop(node, "label") == "Publish at")
                .map(|node| prop(node, "value"))
                .collect()
        }

        /// The readings the window lists, newest first, as their summaries.
        fn readings(window: &ViewInstance) -> Vec<String> {
            of_kind(window.tree(), "ui.ListRow")
                .into_iter()
                .map(|node| prop(node, "title"))
                .collect()
        }
    }

    fn prop(node: &UiNode, name: &str) -> String {
        node.props
            .get(name)
            .map(|value| match value {
                Value::Text(text) => text.clone(),
                other => format!("{other:?}"),
            })
            .unwrap_or_default()
    }

    tilo_test_env::scenario! {
        fn e2e_publisher_1;

        phase the_profile_holds_the_registry_and_the_namespaces_to_claim;
        {
            let p = Publisher::new();
            assert_eq!(p.text("registry"), "https://apps.tilo.so");
            assert_eq!(p.text("domain"), "");
            assert_eq!(p.text("forge_account"), "");
            assert_eq!(p.text("contact"), "");

            let window = p.window();
            Publisher::type_into(&window, "example.com", "lovelace.dev");
            Publisher::type_into(&window, "github:ada", "codeberg:ada");
            Publisher::type_into(&window, "you@example.com", "ada@lovelace.dev");
            Publisher::type_into(&window, "https://apps.tilo.so", "https://apps.example.com");
            assert_eq!(p.text("domain"), "lovelace.dev");
            assert_eq!(p.text("forge_account"), "codeberg:ada");
            assert_eq!(p.text("contact"), "ada@lovelace.dev");
            assert_eq!(p.text("registry"), "https://apps.example.com");
        }

        phase opening_the_app_reads_this_computers_key;
        {
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            p.act("open_key");
            assert_eq!(p.text("key"), "present");
            assert_eq!(p.text("public_key"), PUBLIC);
            assert_eq!(
                p.engine.asks(),
                [("key-state".to_owned(), String::new())],
                "the device is asked for this computer's key, and nothing else"
            );

            p.engine.set_key(NO_KEY);
            p.act("open_key");
            assert_eq!(p.text("key"), "missing");
            assert_eq!(p.text("public_key"), "");

            p.engine.set_key(UNREADABLE);
            p.act("open_key");
            assert_eq!(p.text("key"), "unreadable");
            assert_eq!(p.text("public_key"), "");
        }

        phase the_key_is_made_once_on_this_computer;
        {
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            p.act("create_key");
            assert_eq!(p.text("key"), "present");
            assert_eq!(p.text("public_key"), PUBLIC);
            assert_eq!(p.text("notice_kind"), "success");
            assert_eq!(p.text("notice_title"), "Created your publisher key");
            assert!(
                p.text("notice_detail").contains(PUBLIC),
                "the detail names the public key: {}",
                p.text("notice_detail")
            );
            assert_eq!(
                p.engine.asks(),
                [("create".to_owned(), String::new())],
                "the device makes the key; the app never sees the secret"
            );

            // A machine whose key cannot be made says why.
            let p = Publisher::new();
            p.engine.set_key(UNREADABLE);
            p.act("create_key");
            assert_eq!(p.text("key"), "unreadable");

            // A machine that already has a key never makes a second: the device refuses, and
            // its words are what the window says.
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            p.act("open_key");
            p.engine
                .refuse("create", "this machine already has a publisher key");
            p.act("create_key");
            assert_eq!(p.text("notice_kind"), "error");
            assert!(
                p.text("notice_detail").contains("already has a publisher key"),
                "the window says why the key was not made: {}",
                p.text("notice_detail")
            );
            assert_eq!(p.text("key"), "present");
            assert_eq!(p.text("public_key"), PUBLIC, "the key stays the one it was");
        }

        phase the_proof_line_is_the_public_keys_and_it_copies;
        {
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            p.act("open_key");
            p.act("copy_proof");
            assert_eq!(p.selection.text(), PROOF);
            assert_eq!(p.text("notice_title"), "Copied the proof line.");
            assert_eq!(p.text("notice_detail"), PROOF);

            let p = Publisher::new();
            p.act("copy_proof");
            assert_eq!(p.text("notice_kind"), "error");
            assert!(
                p.text("notice_detail").contains("no publisher key"),
                "nothing to copy before there is a key: {}",
                p.text("notice_detail")
            );
        }

        phase the_key_file_copies_for_ci_and_exports;
        {
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            p.act("copy_secret");
            assert_eq!(
                p.engine.asks(),
                [("key-file".to_owned(), String::new())],
                "the key file comes from the device"
            );
            assert_eq!(
                p.selection.text(),
                r#"{"secret_key_hex":"9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f"}"#
            );
            assert_eq!(
                p.selection.clears_after(),
                Some(std::time::Duration::from_secs(45)),
                "a signing key is copied as a secret: histories and other devices do not keep it"
            );
            assert_eq!(p.text("notice_kind"), "success");
            assert_eq!(p.text("notice_title"), "Copied the key");
            assert!(
                p.text("notice_detail").contains("45 seconds"),
                "the words say when the clipboard clears it: {}",
                p.text("notice_detail")
            );

            let Value::File(file) = p.done("export_key", vec![Value::resource(&p.root)]) else {
                panic!("an export answers a file");
            };
            assert_eq!(file.name, "publisher-key.json");
            let bytes = p.device.read(&file.hash);
            assert_eq!(
                bytes.as_deref().map(String::from_utf8_lossy),
                Some("{\"secret_key_hex\":\"9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f\"}".into()),
                "the file the person keeps is the key file"
            );
            // The save's outcome is what the window says, from the place it went to.
            let saved = |at: &str, cancelled: bool, refused: &str| {
                Value::Tuple(vec![
                    Value::text(at),
                    Value::Bool(cancelled),
                    Value::text(refused),
                ])
            };
            p.done(
                "exported",
                vec![
                    Value::resource(&p.root),
                    saved("publisher-key.json", false, ""),
                ],
            );
            assert_eq!(p.text("notice_title"), "Exported your publisher key");
            assert!(
                p.text("notice_detail").contains("publisher-key.json"),
                "the words say where it went: {}",
                p.text("notice_detail")
            );

            // A closed chooser says so, and writes nothing.
            p.done(
                "exported",
                vec![Value::resource(&p.root), saved("", true, "")],
            );
            assert_eq!(p.text("notice_kind"), "info");
            assert_eq!(p.text("notice_title"), "Export cancelled");

            // A refused save hands its reason.
            p.done(
                "exported",
                vec![
                    Value::resource(&p.root),
                    saved("", false, "the disk is full"),
                ],
            );
            assert_eq!(p.text("notice_kind"), "error");
            assert!(p.text("notice_detail").contains("the disk is full"));
        }

        phase an_application_starts_as_a_job_and_its_answer_is_kept;
        {
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            let window = p.window();
            Publisher::type_into(&window, "example.com", "lovelace.dev");
            Publisher::type_into(&window, "github:ada", "codeberg:ada");
            Publisher::type_into(&window, "you@example.com", "ada@lovelace.dev");
            p.act("apply_for_namespaces");
            assert_eq!(p.text("job"), "apply-1", "the registry call runs as a job");
            let asked = p.engine.jobs();
            assert_eq!(asked.len(), 1);
            assert_eq!(asked[0].0, "apply");
            let ask: serde_json::Value = serde_json::from_str(&asked[0].1).unwrap();
            assert_eq!(ask["registry"], "https://apps.tilo.so");
            assert_eq!(ask["domain"], "lovelace.dev");
            assert_eq!(ask["forge_account"], "codeberg:ada");
            assert_eq!(ask["contact"], "ada@lovelace.dev");

            p.engine
                .set_status(r#"{"state":"done","summary":"pending (dev.lovelace)","error":""}"#);
            p.end();
            assert_eq!(p.text("job"), "", "the call ended");
            assert_eq!(p.text("notice_kind"), "info");
            assert_eq!(p.text("notice_title"), "Application status");
            assert_eq!(p.text("notice_detail"), "pending (dev.lovelace)");
            assert_eq!(
                Publisher::readings(&p.window()),
                ["pending (dev.lovelace)"],
                "the answer is kept as the application's newest reading"
            );

            // A second check joins the first, newest first.
            p.a_minute_later();
            p.engine
                .set_status(r#"{"state":"done","summary":"approved (dev.lovelace)","error":""}"#);
            p.act("check_status");
            p.end();
            assert_eq!(
                Publisher::readings(&p.window()),
                ["approved (dev.lovelace)", "pending (dev.lovelace)"]
            );
        }

        phase an_application_the_registry_knows_nothing_of_says_so;
        {
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            p.act("check_status");
            p.engine
                .set_status(r#"{"state":"done","summary":"","error":""}"#);
            p.end();
            assert_eq!(p.text("notice_title"), "No application yet");
            assert!(
                p.text("notice_detail")
                    .contains("no application from this key"),
                "{}",
                p.text("notice_detail")
            );
        }

        phase a_registry_call_that_fails_says_why;
        {
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            let window = p.window();
            Publisher::type_into(&window, "example.com", "lovelace.dev");
            p.act("apply_for_namespaces");
            assert_eq!(p.text("job"), "apply-1");
            p.engine.set_status(
                r#"{"state":"failed","summary":"","why":"missing proof at DNS TXT _tilo-publisher.lovelace.dev"}"#,
            );
            p.end();
            assert_eq!(p.text("job"), "");
            assert_eq!(p.text("notice_kind"), "error");
            assert!(p.text("notice_detail").contains("missing proof"));
            assert!(
                Publisher::readings(&p.window()).is_empty(),
                "a failed call is no reading of the application"
            );
        }

        phase an_application_that_claims_nothing_is_refused_before_anything_is_sent;
        {
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            p.engine
                .refuse("apply", "name a domain or a forge account to claim");
            p.act("apply_for_namespaces");
            assert_eq!(p.text("job"), "", "nothing runs for an empty application");
            assert_eq!(p.text("notice_kind"), "error");
            assert!(
                p.text("notice_detail")
                    .contains("name a domain or a forge account"),
                "the window says what to claim first: {}",
                p.text("notice_detail")
            );
        }

        phase a_registry_must_be_https_or_this_machine;
        {
            let p = Publisher::new();
            p.engine.set_key(A_KEY);
            let window = p.window();
            Publisher::type_into(&window, "example.com", "lovelace.dev");
            for address in [
                "http://apps.tilo.so",
                "http://localhost.example.com",
                "http://127.0.0.1.example.com",
                "http://0.0.0.0/",
                "http://[::]/",
                "http://[::ffff:127.0.0.1]/",
                "http://localhost@apps.example.com",
                "https://placeholder:placeholder@apps.example.com",
                "https://placeholder@apps.example.com",
                "https://:placeholder@apps.example.com",
                "http://placeholder:placeholder@[::1]:8080",
                "ws://localhost:8080",
                "not a URL",
                "file:///tmp/registry",
                "https://",
            ] {
                Publisher::type_into(&window, "https://apps.tilo.so", address);
                let refused = p.refused("apply_for_namespaces");
                assert!(
                    refused.contains("credential-free https"),
                    "{address}: {refused}"
                );
                assert_eq!(p.text("job"), "", "nothing is sent to a refused address");
            }
            for address in [
                "https://apps.example.com",
                "https://eu1.apps.example.com:8443/base",
                "http://127.0.0.1:8080",
                "http://127.1.2.3:8080",
                "http://localhost:8080",
                "http://localhost.:8080",
                "http://tilo.localhost:8080",
                "http://a.b.localhost.:8080",
                "http://[::1]:8080",
            ] {
                Publisher::type_into(&window, "https://apps.tilo.so", address);
                p.act("apply_for_namespaces");
                assert_ne!(p.text("job"), "", "{address} is a registry");
                p.engine
                    .set_status(r#"{"state":"cancelled","summary":"","error":""}"#);
                p.end();
            }

            // An address saved with credentials still reads as it was saved; the call is
            // what refuses it, so a window never fights a person's typing.
            Publisher::type_into(
                &window,
                "https://apps.tilo.so",
                "https://placeholder:placeholder@apps.example.com",
            );
            assert_eq!(
                p.text("registry"),
                "https://placeholder:placeholder@apps.example.com"
            );
            assert!(
                p.refused("apply_for_namespaces").contains("credential-free https"),
                "a registry with credentials is never called"
            );
        }

        phase the_proof_places_follow_the_claims;
        {
            let p = Publisher::new();
            let window = p.window();
            assert!(
                Publisher::places(&window).is_empty(),
                "no claim, no place to publish the proof"
            );

            Publisher::type_into(&window, "example.com", "lovelace.dev");
            assert_eq!(
                Publisher::places(&p.window()),
                [
                    "DNS TXT _tilo-publisher.lovelace.dev",
                    "or https://lovelace.dev/.well-known/tilo-publisher.txt",
                ]
            );

            let p = Publisher::new();
            let window = p.window();
            Publisher::type_into(&window, "github:ada", "github:ada");
            assert_eq!(
                Publisher::places(&p.window()),
                ["https://github.com/ada/tilo-publisher"]
            );

            let p = Publisher::new();
            let window = p.window();
            Publisher::type_into(&window, "github:ada", "git.example.net:ada");
            assert_eq!(
                Publisher::places(&p.window()),
                ["https://git.example.net/ada/tilo-publisher"]
            );

            let p = Publisher::new();
            let window = p.window();
            Publisher::type_into(&window, "github:ada", "nowhere");
            assert!(
                Publisher::places(&p.window()).is_empty(),
                "a forge without an account has no proof place"
            );
        }

        phase the_window_shows_the_key_and_what_still_has_to_be_done;
        {
            let p = Publisher::new();
            p.act("open_key");
            let window = p.window();
            let labels: Vec<String> = of_kind(window.tree(), "ui.Button")
                .into_iter()
                .map(|node| prop(node, "label"))
                .collect();
            assert!(labels.contains(&"Create key".to_owned()), "{labels:?}");
            assert!(
                !labels.contains(&"Copy proof line".to_owned()),
                "{labels:?}"
            );

            p.engine.set_key(A_KEY);
            p.act("open_key");
            let window = p.window();
            let labels: Vec<String> = of_kind(window.tree(), "ui.Button")
                .into_iter()
                .map(|node| prop(node, "label"))
                .collect();
            for button in [
                "Copy proof line",
                "Copy key for CI",
                "Export key…",
                "Check application",
                "Apply",
            ] {
                assert!(labels.contains(&button.to_owned()), "{button}: {labels:?}");
            }
            let facts: Vec<(String, String)> = of_kind(window.tree(), "ui.Property")
                .into_iter()
                .map(|node| (prop(node, "label"), prop(node, "value")))
                .collect();
            assert!(
                facts.contains(&("Public key".to_owned(), PUBLIC.to_owned())),
                "{facts:?}"
            );
            assert!(
                facts.contains(&("Proof line".to_owned(), PROOF.to_owned())),
                "{facts:?}"
            );
        }

        phase the_create_key_control_runs_the_action_it_is_bound_to;
        {
            let p = Publisher::new();
            p.engine.set_key(NO_KEY);
            p.act("open_key");
            let mut window = p.window();
            let create = of_kind(window.tree(), "ui.Button")
                .into_iter()
                .find(|node| prop(node, "label") == "Create key")
                .expect("the window offers Create key")
                .key
                .clone();
            p.engine.set_key(A_KEY);
            let fired = window.fire(&create, "press");
            window.poll_patches().expect("the window draws");
            assert!(
                p.engine
                    .asks()
                    .iter()
                    .any(|(op, _)| op == "create"),
                "the press runs the action: {fired:?}, asks={:?}",
                p.engine.asks()
            );
            assert_eq!(p.text("key"), "present");
        }

        phase an_unreadable_key_says_what_to_do;
        {
            let p = Publisher::new();
            p.engine.set_key(UNREADABLE);
            p.act("open_key");
            let window = p.window();
            let banners = of_kind(window.tree(), "ui.Banner");
            let words: Vec<String> = banners.iter().map(|node| prop(node, "title")).collect();
            assert!(
                words.iter().any(|title| title.contains("can’t be read")),
                "{words:?}"
            );
        }
    }
}
