//! Camera (`apps/tl/camera`): the cameras a device offers and the one the person shoots with, the
//! address a scanned code opens, the keys a photo and a way back are on, and what a recording and
//! a self-timer show while they run.

#[cfg(test)]
mod cases {
    use crate::common::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tilolang_engine::Push;
    use tilolang_runtime::host_work::{EngineHost, JobHandlers};
    use tilolang_runtime::{ResourceRef, Runtime, Value};

    const APP: &str = include_str!("../../../../apps/tl/camera/app.tl");

    /// The device's camera engine, as `engine.call` and `engine.start` reach it: the cameras it
    /// has, the code the newest frame holds, and a recording.
    #[derive(Clone, Default)]
    struct Device {
        cameras: Rc<RefCell<String>>,
        codes: Rc<RefCell<String>>,
        asked: Rc<RefCell<Vec<String>>>,
        refusal: Rc<RefCell<Option<String>>>,
        /// The handlers a start named, as the device keeps them until the job ends.
        handlers: Rc<RefCell<Vec<JobHandlers>>>,
    }

    impl Device {
        fn answers_cameras(&self, devices: &str, prompt: bool) {
            *self.cameras.borrow_mut() = format!(r#"{{"devices":{devices},"prompt":{prompt}}}"#);
        }

        /// This device refuses the camera, with the words it says why.
        fn refuses(&self, why: &str) {
            *self.refusal.borrow_mut() = Some(why.to_owned());
        }

        fn reads(&self, code: &str) {
            self.reads_codes(&format!(
                r#"[{{"text":{},"x":0.1,"y":0.1,"w":0.2,"h":0.2}}]"#,
                json_text(code)
            ));
        }

        /// The codes the newest frame holds, as the payloads `codes` writes.
        fn reads_codes(&self, codes: &str) {
            *self.codes.borrow_mut() = format!(r#"{{"codes":{codes}}}"#);
        }

        fn asked(&self) -> Vec<String> {
            self.asked.borrow().clone()
        }
    }

    fn json_text(text: &str) -> String {
        serde_json::to_string(text).expect("a payload is text")
    }

    impl EngineHost for Device {
        fn call(&self, _app: &str, op: &str, _input: &str) -> Result<String, String> {
            self.asked.borrow_mut().push(op.to_owned());
            if let Some(why) = self.refusal.borrow().clone() {
                return Err(why);
            }
            match op {
                "cameras" => Ok(self.cameras.borrow().clone()),
                "codes-live" | "codes" => Ok(self.codes.borrow().clone()),
                "ocr" => Ok(r#"{"text":"Scanned words","words":2,"deskew":0.0}"#.to_owned()),
                "pages_pdf" => Ok(r#"{"url":"tilo-blob://scanned.pdf"}"#.to_owned()),
                "stop-record" => Ok(
                    r#"{"video":{"name":"clip.webm","duration_ms":1200,"w":1280,"h":720,"size":9}}"#
                        .to_owned(),
                ),
                other => Err(format!("`{other}` is no op this device runs")),
            }
        }

        fn start(
            &self,
            _app: &str,
            op: &str,
            _input: &str,
            handlers: &JobHandlers,
        ) -> Result<String, String> {
            match op {
                "record" => Ok("devices/ab/jobs/rec-1".to_owned()),
                "scan" => {
                    self.handlers.borrow_mut().push(handlers.clone());
                    Ok("devices/ab/jobs/scan-1".to_owned())
                }
                other => Err(format!("`{other}` is no op this device starts")),
            }
        }

        fn stream(
            &self,
            _app: &str,
            _op: &str,
            _input: &str,
            _push: std::sync::Arc<dyn Push>,
        ) -> Result<String, String> {
            Err("this device shows no moving picture".to_owned())
        }

        fn job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
            let (op, state, detail) = if job.ends_with("scan-1") {
                (
                    "scan",
                    "done",
                    serde_json::json!({"url": "tilo-blob://page-1.png"}),
                )
            } else {
                ("record", "running", serde_json::json!({"url": ""}))
            };
            Ok(Some(serde_json::json!({
                "id": job,
                "op": op,
                "state": state,
                "detail": detail,
            })))
        }

        fn cancel(&self, _job: &str) -> bool {
            true
        }
    }

    struct Camera {
        rt: Runtime,
        app: App,
        root: ResourceRef,
        device: Device,
        clock: Rc<RefCell<String>>,
    }

    impl Camera {
        fn new() -> Self {
            Self::with_clock("2026-11-24T09:00:00Z")
        }

        fn with_clock(at: &str) -> Self {
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            let clock = Rc::new(RefCell::new(at.to_owned()));
            let read = Rc::clone(&clock);
            rt.set_clock(move || read.borrow().clone());
            let device = Device::default();
            rt.set_engine(device.clone());
            // A capture and a scanned page are files: the device's content store holds them.
            rt.set_blobs(Files::default());
            let app = App::compile(APP, &[]);
            app.load(&rt);
            let root = rt.create_root("Camera").unwrap();
            Self {
                rt,
                app,
                root,
                device,
                clock,
            }
        }

        fn call(&self, action: &str, args: Vec<Value>) -> tilolang_runtime::InvokeOutcome {
            let id = self.app.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .unwrap_or_else(|error| panic!("{action}: {error:?}"))
        }

        fn read(&self, at: &ResourceRef, field: &str) -> Value {
            self.rt.read(at, field).unwrap()
        }

        fn set_clock(&self, at: &str) {
            *self.clock.borrow_mut() = at.to_owned();
        }

        /// The person's preferences, made by the app's own action.
        fn prefs(&self) -> ResourceRef {
            returned_ref(self.call("prefs_of", vec![Value::resource(&self.root)]))
        }

        /// Drives the job `job` as the device does: runs the `done:` action its start named.
        fn settles(&self, job: &str) {
            let record = self
                .device
                .job(job)
                .unwrap()
                .unwrap_or_else(|| panic!("the device keeps `{job}`"));
            let kept = self
                .device
                .handlers
                .borrow()
                .last()
                .cloned()
                .expect("a job was started");
            let handler = kept.done.expect("the start named its end");
            let call = self.rt.job_call(&handler, &record).unwrap();
            self.rt
                .invoke_action(&me(), call)
                .unwrap_or_else(|error| panic!("`{job}`'s handler: {error:?}"));
        }

        fn view(&self, name: &str) -> tilolang_runtime::ViewInstance {
            self.rt
                .open_view(
                    &me(),
                    &self.app.view(name),
                    vec![Value::resource(&self.root)],
                )
                .unwrap()
        }

        /// The window at one of its pages: the scanner, the documents or the settings stand in
        /// the viewfinder's window, chosen by its page state, as a chip or a place does.
        fn page(&self, page: &str) -> tilolang_runtime::ViewInstance {
            self.rt
                .stage_view_state("so.tilo.camera", "page", page)
                .unwrap();
            self.view("viewfinder")
        }
    }

    /// The labels and links a tree shows.
    fn buttons(tree: &tilolang_runtime::UiNode) -> Vec<String> {
        of_kind(tree, "ui.Button")
            .iter()
            .filter_map(|node| match node.props.get("label") {
                Some(Value::Text(label)) => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    fn links(tree: &tilolang_runtime::UiNode) -> Vec<String> {
        of_kind(tree, "ui.Link")
            .iter()
            .filter_map(|node| match node.props.get("url") {
                Some(Value::Text(url)) => Some(url.clone()),
                _ => None,
            })
            .collect()
    }

    /// What the tree's texts say.
    fn texts(tree: &tilolang_runtime::UiNode) -> Vec<String> {
        of_kind(tree, "ui.Text")
            .iter()
            .filter_map(|node| match node.props.get("value") {
                Some(Value::Text(text)) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// Whether any prop of any node is the text `wanted`.
    fn any_prop_text(tree: &tilolang_runtime::UiNode, wanted: &str) -> bool {
        tree.props.values().any(|value| match value {
            Value::Text(text) => text.contains(wanted),
            _ => false,
        }) || tree
            .children
            .iter()
            .any(|child| any_prop_text(child, wanted))
    }

    tilo_test_env::scenario! {
        fn camera_chooses_its_camera_opens_scanned_codes_and_shows_what_it_records;

        phase the_viewfinder_choices_press_before_a_preference_was_ever_written;
        {
            let c = Camera::new();
            let mut viewfinder = c.page("camera");
            viewfinder.poll_patches().unwrap();
            let grid = of_kind(viewfinder.tree(), "ui.Chip")
                .into_iter()
                .find(|chip| chip.props.get("label") == Some(&Value::text("Grid")))
                .expect("the grid chip");
            viewfinder
                .fire(&grid.key, "press")
                .expect("the grid chip presses with no preferences written");
            assert_eq!(c.read(&c.prefs(), "grid"), Value::Bool(false));
        }

        phase the_settings_render_before_a_preference_was_ever_written;
        {
            let c = Camera::new();
            // Nothing was written yet: the capture choices draw, and the switches that bind to a
            // record say what they wait for rather than binding to a record that is not there.
            let mut settings = c.page("settings");
            settings.poll_patches().unwrap();
            assert!(
                any_prop_text(settings.tree(), "Self-timer"),
                "the settings draw their controls with no saved preferences: {}",
                dump(settings.tree())
            );
            assert!(
                any_prop_text(settings.tree(), "Show the grid"),
                "the viewfinder choices stand too: {}",
                dump(settings.tree())
            );
            // The choices are chips over the person's record, kept the first time one is used.
            c.call(
                "set_grid",
                vec![Value::resource(&c.root), Value::Bool(false)],
            );
            assert_eq!(c.read(&c.prefs(), "grid"), Value::Bool(false));
            settings.poll_patches().unwrap();
            assert!(
                !of_kind(settings.tree(), "ui.Chip")
                    .iter()
                    .any(|chip| chip.props.get("selected") == Some(&Value::Bool(true))
                        && chip.props.get("label") == Some(&Value::text("Show the grid"))),
                "the chip shows the choice the person made"
            );
        }

        phase the_settings_lists_each_camera_and_the_person_chooses_one;
        {
            let c = Camera::new();
            c.device.answers_cameras(
                r#"[{"device":"cam-1","label":"Built-in"},{"device":"cam-2","label":"Studio"}]"#,
                true,
            );
            c.call("list_cameras", vec![Value::resource(&c.root)]);
            let prefs = c.prefs();
            assert_eq!(
                match c.read(&prefs, "cameras") {
                    Value::List(cameras) => cameras.len(),
                    other => panic!("cameras read {other:?}"),
                },
                2,
                "each camera the device offered is kept"
            );
            let mut page = c.page("settings");
            page.poll_patches().unwrap();
            let labels = buttons(page.tree());
            let rows: Vec<String> = of_kind(page.tree(), "ui.ListRow")
                .iter()
                .filter_map(|row| match row.props.get("title") {
                    Some(Value::Text(title)) => Some(title.clone()),
                    _ => None,
                })
                .collect();
            assert!(
                rows.iter().any(|row| row == "Built-in") && rows.iter().any(|row| row == "Studio"),
                "one row per camera: {rows:?}"
            );
            assert!(
                rows.iter().any(|row| row == "This computer's default camera"),
                "the system's own choice is offered: {rows:?}"
            );
            assert!(
                labels.iter().any(|label| label == "Look for cameras"),
                "the page offers a refresh: {labels:?}"
            );
            assert!(
                any_prop_text(page.tree(), "asks this computer for permission"),
                "a device that asks permission says so"
            );

            // The lens the viewfinder shows cycles Rear, Front, Ultra-wide and back.
            let lens = |c: &Camera| match c.read(&c.prefs(), "lens") {
                Value::Enum(kind) => kind.variant,
                other => panic!("lens read {other:?}"),
            };
            let facing = c
                .app
                .meta()
                .enums
                .iter()
                .find(|e| e.name == "Facing")
                .expect("the lens enum");
            let case = |name: &str| {
                facing
                    .variants
                    .iter()
                    .find(|case| case.name == name)
                    .unwrap_or_else(|| panic!("Facing has {name}"))
                    .id
                    .clone()
            };
            for wanted in ["front", "wide", "back"] {
                c.call("cycle_lens", vec![Value::resource(&c.root)]);
                assert_eq!(lens(&c), case(wanted), "the lens cycles to {wanted}");
            }

            // Choosing the studio camera is the camera the engine is then asked for.
            c.call(
                "use_camera",
                vec![Value::resource(&c.root), Value::text("cam-2")],
            );
            assert_eq!(c.read(&c.prefs(), "device"), Value::text("cam-2"));
            assert!(
                any_prop_text(c.page("camera").tree(), "Studio"),
                "the viewfinder names the camera it shoots with"
            );
            // Asking again forgets the choice and asks the device once more.
            let asked = c.device.asked().len();
            c.call("retry_camera", vec![Value::resource(&c.root)]);
            assert_eq!(c.read(&c.prefs(), "device"), Value::text(""));
            assert_eq!(
                c.device.asked().len(),
                asked + 1,
                "the refresh asks the engine for its cameras again"
            );

            // A computer with no camera says so rather than listing none.
            c.device.answers_cameras("[]", false);
            c.call("list_cameras", vec![Value::resource(&c.root)]);
            let mut page = c.page("settings");
            page.poll_patches().unwrap();
            assert!(
                any_prop_text(page.tree(), "No camera found"),
                "an empty list is said: {:?}",
                buttons(page.tree())
            );
        }

        phase a_scanned_code_opens_the_address_its_kind_names;
        {
            let c = Camera::new();
            // A MATMSG code writes an address and a subject, not a `mailto:` payload.
            c.device.reads("MATMSG:TO:team@example.com;SUB:Hello there;;");
            c.call("look", vec![Value::resource(&c.root)]);
            let mut scanner = c.page("scan");
            scanner.poll_patches().unwrap();
            let opened = links(scanner.tree());
            assert_eq!(
                opened,
                ["mailto:team@example.com?subject=Hello%20there"],
                "Write email opens the address the code names: {opened:?}"
            );

            // A contact card's phone is a `tel:` link, not the card's text.
            c.device.reads(
                "BEGIN:VCARD\nVERSION:3.0\nFN:Ada Lovelace\nTEL:+49301234\nEMAIL:ada@example.com\nEND:VCARD",
            );
            c.call("look", vec![Value::resource(&c.root)]);
            scanner.poll_patches().unwrap();
            let opened = links(scanner.tree());
            assert_eq!(
                opened,
                ["tel:+49301234"],
                "Call opens the phone number the card names: {opened:?}"
            );

            // A network's code carries no address to open, only what to copy.
            c.device.reads("WIFI:T:WPA;S:Studio;P:secret;;");
            c.call("look", vec![Value::resource(&c.root)]);
            scanner.poll_patches().unwrap();
            assert!(links(scanner.tree()).is_empty(), "a network opens nothing");
        }

        phase space_takes_the_photo_and_escape_is_the_windows_way_back;
        {
            let c = Camera::new();
            let shutter = c.app.meta().action_named("shutter").expect("the shutter");
            assert_eq!(
                shutter.key.as_deref(),
                Some("space"),
                "Space presses the shutter"
            );
            // The scanner and the document scanner are places the window goes into, opened with
            // `open(c, view: ...)`: the window's Back leaves them, and Escape takes that Back
            // (the toolkit's own `escape_pops_the_apps_page_stack`). The app claims no Escape of
            // its own, which would take the key from the way back.
            assert!(
                c.app
                    .meta()
                    .actions
                    .iter()
                    .all(|action| action.key.as_deref() != Some("escape")),
                "no action of the app takes Escape from the window's way back"
            );
        }

        phase a_recording_shows_its_elapsed_time;
        {
            let c = Camera::new();
            c.call("use_mode", vec![Value::resource(&c.root), Value::text("video")]);
            c.call("start_recording", vec![Value::resource(&c.root)]);
            assert_eq!(c.read(&c.prefs(), "recording"), Value::text("devices/ab/jobs/rec-1"));
            assert!(
                matches!(
                    c.read(&c.prefs(), "recording_since"),
                    Value::Opt(Some(_))
                ),
                "the recording names the instant it began"
            );
            let mut view = c.page("camera");
            view.poll_patches().unwrap();
            let counting = of_kind(view.tree(), "ui.Countdown");
            assert_eq!(counting.len(), 1, "the recording counts as it runs");
            assert_eq!(
                counting[0].props.get("label"),
                Some(&Value::text("Recording")),
                "and says what it counts"
            );
            // Stopping it forgets the instant, so nothing counts any more.
            c.call("stop_recording", vec![Value::resource(&c.root)]);
            assert_eq!(c.read(&c.prefs(), "recording"), Value::text(""));
            assert_eq!(c.read(&c.prefs(), "recording_since"), Value::Opt(None));
        }

        phase the_self_timer_counts_visible_seconds_with_a_way_to_cancel;
        {
            let c = Camera::new();
            c.call("set_timer", vec![Value::resource(&c.root), Value::Int(3)]);
            c.call("arm_timer", vec![Value::resource(&c.root)]);
            assert!(
                matches!(c.read(&c.prefs(), "shutter_at"), Value::Opt(Some(_))),
                "the self-timer names the instant it fires"
            );
            let mut view = c.page("camera");
            view.poll_patches().unwrap();
            assert!(
                any_prop_text(view.tree(), "Tap the shutter to cancel"),
                "the countdown says how to stop it"
            );
            assert!(
                texts(view.tree()).iter().any(|text| text == "3"),
                "the seconds left stand on the screen: {:?}",
                texts(view.tree())
            );
            // The window counts each second: the number on screen follows the clock.
            let every = of_kind(view.tree(), "ui.Timer")
                .iter()
                .find(|node| match node.props.get("every") {
                    Some(Value::Float(seconds)) => (*seconds - 1.0).abs() < 1e-9,
                    Some(Value::Int(seconds)) => *seconds == 1,
                    _ => false,
                })
                .map(|node| node.key.clone())
                .expect("the window counts every second");
            c.set_clock("2026-11-24T09:00:01Z");
            view.fire(&every, "tick").unwrap();
            view.poll_patches().unwrap();
            assert!(
                texts(view.tree()).iter().any(|text| text == "2"),
                "a second later the countdown reads two: {:?}",
                texts(view.tree())
            );
            // The shutter's own label offers the cancel the countdown names.
            assert!(
                buttons(view.tree()).iter().any(|label| label == "Cancel capture timer"),
                "the shutter cancels the timer: {:?}",
                buttons(view.tree())
            );
        }

        phase a_picture_with_several_codes_offers_each_and_acts_on_the_one_picked;
        {
            let c = Camera::new();
            c.device.reads_codes(&format!(
                r#"[{{"text":"https://example.com/one","x":0.1,"y":0.1,"w":0.2,"h":0.2}},{{"text":{},"x":0.4,"y":0.4,"w":0.3,"h":0.3}}]"#,
                json_text("WIFI:T:WPA;S:Studio;P:secret;;")
            ));
            c.call("look", vec![Value::resource(&c.root)]);
            assert_eq!(
                c.read(&c.prefs(), "found"),
                Value::text("https://example.com/one"),
                "the first code is the one the window acts on until another is picked"
            );
            assert_eq!(
                match c.read(&c.prefs(), "found_codes") {
                    Value::List(codes) => codes.len(),
                    other => panic!("found_codes read {other:?}"),
                },
                2,
                "every code the picture held is kept"
            );
            let mut scanner = c.page("scan");
            scanner.poll_patches().unwrap();
            let listed: Vec<String> = of_kind(scanner.tree(), "ui.ListRow")
                .iter()
                .filter_map(|row| match row.props.get("title") {
                    Some(Value::Text(title)) => Some(title.clone()),
                    _ => None,
                })
                .collect();
            assert!(
                listed.iter().any(|row| row == "https://example.com/one")
                    && listed.iter().any(|row| row == "Studio"),
                "each code is a row of its own: {listed:?}"
            );

            // Picking the network is acting on it: its place in the picture, and the actions a
            // network offers, not the link's.
            let network = of_kind(scanner.tree(), "ui.ListRow")
                .into_iter()
                .find(|row| row.props.get("title") == Some(&Value::text("Studio")))
                .expect("the network's row");
            scanner.fire(&network.key, "activate").unwrap();
            scanner.poll_patches().unwrap();
            assert_eq!(
                c.read(&c.prefs(), "found"),
                Value::text("WIFI:T:WPA;S:Studio;P:secret;;")
            );
            assert_eq!(c.read(&c.prefs(), "found_w"), Value::Float(0.3));
            assert!(links(scanner.tree()).is_empty(), "a network opens nothing");
            assert!(
                buttons(scanner.tree()).iter().any(|label| label == "Copy password"),
                "the picked network offers its password: {:?}",
                buttons(scanner.tree())
            );
        }

        phase a_document_gains_pages_reads_text_and_exports_them;
        {
            let c = Camera::new();
            // A page asked for with no scanner chosen says what is missing, and starts nothing.
            c.call("capture_page", vec![Value::resource(&c.root)]);
            let session = returned_ref(c.call("session_of", vec![Value::resource(&c.root)]));
            assert_eq!(
                c.read(&session, "failed"),
                Value::text("Choose a document scanner first")
            );
            c.call(
                "set_scanner",
                vec![Value::resource(&c.root), Value::text("devices/ab/scanner")],
            );

            // The page the scanner makes joins the document, named for the scanner it came from.
            c.call("capture_page", vec![Value::resource(&c.root)]);
            assert_eq!(
                c.read(&session, "job"),
                Value::text("devices/ab/jobs/scan-1"),
                "the scan runs as the device's job"
            );
            c.settles("devices/ab/jobs/scan-1");
            let mut page = c.page("documents");
            page.poll_patches().unwrap();
            assert!(
                any_prop_text(page.tree(), "Page 1 of 1"),
                "the document says where the page stands: {:?}",
                texts(page.tree())
            );

            // A second page stands after the first, and the document acts on the one shown.
            c.call("capture_page", vec![Value::resource(&c.root)]);
            c.settles("devices/ab/jobs/scan-1");
            assert_eq!(c.read(&session, "selected"), Value::Int(1));
            page.poll_patches().unwrap();
            assert!(
                any_prop_text(page.tree(), "Page 2 of 2"),
                "the second page is where the document stands: {:?}",
                texts(page.tree())
            );
            c.call("move_page", vec![Value::resource(&c.root), Value::Bool(false)]);
            assert_eq!(c.read(&session, "selected"), Value::Int(0));
            c.call("remove_page", vec![Value::resource(&c.root)]);
            assert_eq!(c.read(&session, "selected"), Value::Int(0));

            // Its text is read in the language chosen, and the pages are exported as one PDF.
            c.call("recognize_text", vec![Value::resource(&c.root)]);
            c.call("document_pdf", vec![Value::resource(&c.root)]);
            let asked = c.device.asked();
            assert!(
                asked.iter().any(|op| op == "ocr"),
                "the page's text is read: {asked:?}"
            );
            assert!(
                asked.iter().any(|op| op == "pages_pdf"),
                "the document is exported as one PDF: {asked:?}"
            );
        }

        phase scanned_codes_are_history_that_moves_and_is_capped;
        {
            let c = Camera::new();
            for raw in ["https://example.com/a", "https://example.com/b"] {
                c.device.reads(raw);
                c.call("look", vec![Value::resource(&c.root)]);
                c.call("keep_scan", vec![Value::resource(&c.root)]);
            }
            let held = |c: &Camera| match c.read(&c.root, "scans") {
                Value::List(scans) => scans.len(),
                other => panic!("scans read {other:?}"),
            };
            assert_eq!(held(&c), 2, "each kept code is one entry");
            // The same code seen again moves rather than repeating.
            c.device.reads("https://example.com/a");
            c.call("look", vec![Value::resource(&c.root)]);
            c.call("keep_scan", vec![Value::resource(&c.root)]);
            assert_eq!(held(&c), 2, "a code seen again is the entry already there");
            // A history is a short memory: the oldest entry leaves as a new one arrives.
            for n in 0..30 {
                c.call(
                    "record_scan",
                    vec![Value::resource(&c.root), Value::text(format!("code {n}"))],
                );
            }
            assert_eq!(held(&c), 24, "the history keeps the newest 24 codes");
            // Capture preferences and the screens are the person's, not the resource's.
            c.call("set_timer", vec![Value::resource(&c.root), Value::Int(3)]);
            c.call("set_grid", vec![Value::resource(&c.root), Value::Bool(false)]);
            assert_eq!(c.read(&c.root, "recent"), Value::Opt(None));
            // History reads the action's own sentence, as the old app's entries did.
            let capture = c.app.meta().action_named("register_capture").expect("the capture");
            assert_eq!(capture.did.as_deref(), Some("took a photo or a video"));
            let record = c.app.meta().action_named("record_scan").expect("the scan");
            assert_eq!(record.did.as_deref(), Some("scanned a code"));
        }

        phase a_scanned_code_is_dismissed_and_kept_only_when_asked;
        {
            let c = Camera::new();
            c.device.reads("https://example.com/hello");
            c.call("look", vec![Value::resource(&c.root)]);
            let mut scanner = c.page("scan");
            scanner.poll_patches().unwrap();
            assert!(
                buttons(scanner.tree()).iter().any(|label| label == "Dismiss"),
                "the result offers a way to put it away: {:?}",
                buttons(scanner.tree())
            );
            let kept = match c.read(&c.root, "scans") {
                Value::List(scans) => scans.len(),
                other => panic!("scans read {other:?}"),
            };
            c.call("dismiss_code", vec![Value::resource(&c.root)]);
            assert_eq!(c.read(&c.prefs(), "found"), Value::text(""));
            assert_eq!(
                match c.read(&c.root, "scans") {
                    Value::List(scans) => scans.len(),
                    other => panic!("scans read {other:?}"),
                },
                kept,
                "dismissing the result adds nothing to the history"
            );
            scanner.poll_patches().unwrap();
            assert!(
                !buttons(scanner.tree()).iter().any(|label| label == "Dismiss"),
                "nothing found, nothing to dismiss: {:?}",
                buttons(scanner.tree())
            );
        }

        phase a_moving_picture_the_device_cannot_show_is_said_in_its_window;
        {
            // The engine is refused where a media library is missing, before it is called: the
            // app hears the refusal as any engine call's and says it, never dying on it.
            let c = Camera::new();
            c.call("list_cameras", vec![Value::resource(&c.root)]);
            c.call("start_look", vec![Value::resource(&c.root)]);
            let mut viewfinder = c.page("camera");
            viewfinder.poll_patches().unwrap();
            assert!(
                any_prop_text(viewfinder.tree(), "this device shows no moving picture"),
                "the window says what the camera cannot do: {}",
                dump(viewfinder.tree())
            );
            assert!(
                any_prop_text(viewfinder.tree(), "Camera unavailable"),
                "the window titles what it cannot do: {:?}",
                texts(viewfinder.tree())
            );
        }

        phase a_refused_camera_offers_the_privacy_settings_that_answer_it;
        {
            let c = Camera::new();
            c.device.refuses("access to the device was refused");
            c.call("list_cameras", vec![Value::resource(&c.root)]);
            let mut settings = c.page("settings");
            settings.poll_patches().unwrap();
            assert!(
                any_prop_text(settings.tree(), "access to the device was refused"),
                "the refusal is said in the window: {:?}",
                texts(settings.tree())
            );
            assert!(
                buttons(settings.tree())
                    .iter()
                    .any(|label| label == "Camera privacy settings"),
                "the settings offer the privacy page that answers a refusal: {:?}",
                buttons(settings.tree())
            );
            let mut viewfinder = c.page("camera");
            viewfinder.poll_patches().unwrap();
            assert!(
                any_prop_text(viewfinder.tree(), "Open camera privacy settings"),
                "the viewfinder offers it where the refusal is read: {}",
                dump(viewfinder.tree())
            );
        }
    }
}
