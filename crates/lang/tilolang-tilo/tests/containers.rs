//! Containers end to end: the window over the device's `containers` reading, the verbs it runs on
//! it, the draft a person (or an agent) fills, and the pull the app's engine answers.

use std::cell::RefCell;
use std::rc::Rc;

use tilolang::IdsLock;
use tilolang_runtime::files::{Entry, FileTarget, FilesHost, TrashEntry};
use tilolang_runtime::host_work::{EngineHost, JobHandlers};
use tilolang_runtime::{ActionRef, Actor, ResourceRef, Value, ViewInstance};
use tilolang_tilo::host::Host;

use crate::fixtures::invoker::{Sent, invoke_confirmed};

const SOURCE: &str = include_str!("../../../../apps/tl/containers/app.tl");
const APP: &str = "so.tilo.containers";

/// What the device publishes: one running container with logs, one stopped, an image, a volume
/// and a distrobox.
const READING: &str = r#"{
  "serving": true,
  "connection": "Podman 5.4, rootless",
  "live": true,
  "containers": [
    {
      "id": "9f3c1a7be4d2c0118af26b5d4e9f01a2",
      "name": "web-frontend",
      "image": "docker.io/library/nginx:1.27-alpine",
      "state": "running",
      "status_detail": "Up 4 hours",
      "command": "nginx -g 'daemon off;'",
      "created": "4 hours ago",
      "ports": [{"host_port": 8080, "container_port": 80, "protocol": "tcp"}],
      "mounts": [{"source": "site", "destination": "/usr/share/nginx/html", "read_only": true}],
      "env": [{"name": "TZ", "value": "UTC"}],
      "labels": [{"name": "io.tilo.cluster", "value": "dev-stack"}],
      "stats": {
        "available": true,
        "cpu_percent": 0.07,
        "mem_bytes": 18874368,
        "mem_limit_bytes": 268435456,
        "net_rx_bytes": 4812344,
        "net_tx_bytes": 19004221,
        "block_read_bytes": 1204224,
        "block_write_bytes": 90112,
        "pids": 5,
        "fetched_unix_ms": 1760000000000
      },
      "logs": ["GET / 200", "WARN upstream slow", "ERROR upstream gone"],
      "logs_error": null,
      "logs_fetched_unix_ms": 1760000000000
    },
    {
      "id": "e0b3a7c9f2d14e6b8c0a3f5d7e9b1c2d",
      "name": "build-runner",
      "image": "ghcr.io/northwind/ci-runner:latest",
      "state": "exited",
      "status_detail": "Exited (0) 2 hours ago",
      "command": "/runner/entrypoint.sh",
      "created": "yesterday",
      "ports": [],
      "mounts": [],
      "env": [],
      "labels": [],
      "stats": {"available": false, "cpu_percent": 0.0, "mem_bytes": 0, "mem_limit_bytes": 0,
                "net_rx_bytes": 0, "net_tx_bytes": 0, "block_read_bytes": 0,
                "block_write_bytes": 0, "pids": 0, "fetched_unix_ms": null},
      "logs": [],
      "logs_error": null,
      "logs_fetched_unix_ms": null
    }
  ],
  "images": [
    {"id": "img1", "repository": "docker.io/library/nginx", "tag": "1.27-alpine",
     "size_bytes": 50000000, "created": "a week ago", "in_use_by": 1}
  ],
  "volumes": [
    {"name": "pgdata", "driver": "local", "mountpoint": "/home/ada/.local/share/containers/volumes/pgdata/_data",
     "created": "a week ago", "in_use_by": 1}
  ],
  "distroboxes": [
    {"name": "toolbox", "image": "fedora:41", "state": "running", "status_detail": "Up 2 hours"}
  ],
  "pending": [],
  "problem": null
}"#;

/// A computer with no podman.
const MISSING: &str = r#"{
  "serving": false,
  "connection": "Podman didn't respond: podman is not on this computer",
  "live": false,
  "containers": [], "images": [], "volumes": [], "distroboxes": [],
  "pending": [], "problem": null
}"#;

fn me() -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"))
}

fn reading() -> ResourceRef {
    ResourceRef::parse_id("containers", "so.tilo.device#Containers").expect("a resource id")
}

/// What the app opened as a shell.
#[derive(Clone, Default)]
struct Shells(Rc<RefCell<Vec<(String, String)>>>);

impl FilesHost for Shells {
    fn list(&self, _path: &str) -> Result<Vec<Entry>, String> {
        Err("this test reads no disk".to_owned())
    }

    fn stat(&self, _path: &str) -> Result<Option<Entry>, String> {
        Err("this test reads no disk".to_owned())
    }

    fn read(&self, _path: &str) -> Result<Vec<u8>, String> {
        Err("this test reads no disk".to_owned())
    }

    fn watch(&self, _path: &str, _run: &str) -> Result<String, String> {
        Err("this test watches nothing".to_owned())
    }

    fn trash(&self, _path: &str) -> Result<TrashEntry, String> {
        Err("this test trashes nothing".to_owned())
    }

    fn open(&self, _file: FileTarget<'_>) -> Result<(), String> {
        Err("this test opens nothing".to_owned())
    }

    fn container_shell(&self, container: &str, engine: &str) -> Result<(), String> {
        self.0
            .borrow_mut()
            .push((container.to_owned(), engine.to_owned()));
        Ok(())
    }
}

/// The app's engine: one pull job, and what its start named as the pull moves and ends.
#[derive(Clone, Default)]
struct Pulls {
    asked: Rc<RefCell<Vec<(String, String)>>>,
    handlers: Rc<RefCell<Vec<JobHandlers>>>,
    /// How the pull stands, as the device says it: the job's detail while it runs.
    state: Rc<RefCell<String>>,
}

/// The pull's record as the device that holds it says it stands.
fn record(state: &str, detail: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"id": "pull-1", "op": "pull", "state": state, "detail": detail})
}

impl EngineHost for Pulls {
    fn call(&self, app: &str, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("`{op}` is no op this device runs for {app}"))
    }

    fn start(
        &self,
        app: &str,
        op: &str,
        input: &str,
        handlers: &JobHandlers,
    ) -> Result<String, String> {
        self.asked
            .borrow_mut()
            .push((app.to_owned(), format!("{op} {input}")));
        self.handlers.borrow_mut().push(handlers.clone());
        Ok("pull-1".to_owned())
    }

    fn job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
        if job != "pull-1" {
            return Err(format!("no job `{job}` runs on this device"));
        }
        Ok(tilolang_engine::record_of(job, &self.state.borrow()))
    }

    fn cancel(&self, job: &str) -> bool {
        job == "pull-1"
    }
}

struct Installed {
    host: Host,
    root: ResourceRef,
    view: String,
    actions: Vec<(String, String)>,
    keys: Vec<(String, String)>,
    sent: Sent,
    shells: Shells,
    pulls: Pulls,
}

impl Installed {
    /// The app as a German window reads it: its catalogue installed in German and resolved by the
    /// toolkit's words.
    fn in_german(reading_json: &str) -> Self {
        let german = tilolang::messages::module_catalogue(include_str!(
            "../../../../apps/tl/containers/locales/de-DE.ftl"
        ));
        tilo_ui_base::i18n::I18nManager::install(
            "en-US",
            "de-DE",
            &[("en-US", ""), ("de-DE", german.as_str())],
        )
        .expect("the German words");
        let app = Self::new(reading_json);
        app.host.set_words(Toolkit);
        // The host's sizes read in German too: a host that runs no window keeps no person's
        // formats, so the test hands it the same formatter a task host sets.
        app.host.runtime().set_size_by(|bytes, binary| {
            let formats = tilo_formats::RegionFormats::default();
            if binary {
                tilo_formats::mebibytes(bytes, formats, "de-DE")
            } else {
                tilo_formats::size(bytes, formats, "de-DE")
            }
        });
        app.host.runtime().set_size_of_by(|part, whole| {
            tilo_formats::size_of(
                part,
                whole,
                tilo_formats::RegionFormats::default(),
                "de-DE",
                tilo_ui_base::format::words(),
            )
        });
        app.host.runtime().set_memory_by(|bytes| {
            tilo_formats::memory(bytes, tilo_formats::RegionFormats::default(), "de-DE")
        });
        app.host.runtime().set_memory_of_by(|part, whole| {
            tilo_formats::memory_of(
                part,
                whole,
                tilo_formats::RegionFormats::default(),
                "de-DE",
                tilo_ui_base::format::words(),
            )
        });
        app
    }

    fn new(reading_json: &str) -> Self {
        let host = Host::new(me(), || None).expect("a host");
        // Only the packages the app `use`s: the whole platform carries the actions package the
        // host already runs, and a host loads one package once.
        let metas = tilolang_tilo::platform::named_platform_packages(SOURCE)
            .expect("the platform's packages read");
        for meta in &metas {
            host.runtime()
                .load_foreign(meta.clone())
                .expect("the device is loaded");
        }
        let ids = IdsLock::parse(include_str!("../../../../apps/tl/containers/app.ids"))
            .expect("the app's ids");
        let compiled = tilolang::compile_package(SOURCE, &ids, &metas)
            .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
        let package = host.load_compiled(&compiled).expect("the app loads");
        let view = package
            .meta
            .views
            .iter()
            .find(|view| view.name == "window")
            .expect("the window view")
            .id
            .clone();
        let actions = package
            .meta
            .actions
            .iter()
            .map(|action| (action.name.clone(), action.id.clone()))
            .collect();
        // The keys the app declares: its actions' by their names, and its window's places' by the
        // action that opens each (`show-images`).
        let keys = package
            .meta
            .actions
            .iter()
            .filter_map(|action| action.key.clone().map(|key| (action.name.clone(), key)))
            .chain(package.meta.views.iter().flat_map(|view| {
                view.places.iter().filter_map(|place| {
                    let shows = tilolang_tilo::publish::show_place_id(&place.name);
                    place.key.clone().map(|key| (shows, key))
                })
            }))
            .collect();
        let sent = Sent::default();
        // The app's own actions run here, as its window's do; what it asks of the device's
        // engine is sent, since the device is a package this host only reads.
        host.runtime().set_foreign_invoker(sent.clone());
        host.runtime()
            .set_reading(&reading(), reading_json)
            .expect("the reading is set");
        let root = host.root_of(APP).expect("the app's root");
        Self {
            host,
            root,
            view,
            actions,
            keys,
            sent,
            shells: Shells::default(),
            pulls: Pulls::default(),
        }
    }

    fn action_id(&self, name: &str) -> String {
        self.actions
            .iter()
            .find(|(asked, _)| asked == name)
            .map_or_else(|| panic!("no action {name}"), |(_, id)| id.clone())
    }

    fn key_of(&self, name: &str) -> Option<&str> {
        self.keys
            .iter()
            .find(|(asked, _)| asked == name)
            .map(|(_, key)| key.as_str())
    }

    fn with_engine(self) -> Self {
        self.host.runtime().set_engine(self.pulls.clone());
        self.host.runtime().set_device_files(self.shells.clone());
        self
    }

    fn call(&self, name: &str, args: Vec<Value>) -> Value {
        let id = self
            .actions
            .iter()
            .find(|(asked, _)| asked == name)
            .map_or_else(|| panic!("no action {name}"), |(_, id)| id.clone());
        match invoke_confirmed(&self.host, &me(), (id.as_str(), args))
            .unwrap_or_else(|why| panic!("{name} runs: {why}"))
        {
            tilolang_runtime::InvokeOutcome::Done(value) => value,
            other => panic!("{name} answers {other:?}"),
        }
    }

    fn window(&self) -> ViewInstance {
        self.window_showing(&[])
    }

    /// The window with the view state `states` names, drawn with every row: what a person sees
    /// rather than what a scroll would have to reach.
    fn window_showing(&self, states: &[(&str, &str)]) -> ViewInstance {
        for (state, value) in states {
            self.host
                .runtime()
                .stage_view_state(APP, state, value)
                .expect("the window's state");
        }
        let mut window = self
            .host
            .runtime()
            .open_view(&me(), &self.view, vec![Value::resource(&self.root)])
            .expect("the window opens");
        window
            .set_lazy_rows(false)
            .expect("the window draws its rows");
        window.poll_patches().expect("the window answers");
        window
    }

    fn root_value(&self) -> Value {
        Value::resource(&self.root)
    }

    /// The device runs what the pull's start named, now that it stands as `record` says: the
    /// handler it kept, filled with the job.
    fn moves(
        &self,
        handler: fn(&JobHandlers) -> Option<serde_json::Value>,
        record: &serde_json::Value,
    ) {
        let kept = {
            let kept = self.pulls.handlers.borrow();
            handler(kept.last().expect("a start came before its job moved"))
                .expect("the start named this handler")
        };
        *self.pulls.state.borrow_mut() = record["detail"].to_string();
        let call = self
            .host
            .runtime()
            .job_call(&kept, record)
            .expect("the handler's call");
        invoke_confirmed(&self.host, &me(), call).expect("the handler runs");
    }
}

/// The toolkit's words, as a host resolves them: the catalogues a package carries and the one
/// installed for the person's language.
struct Toolkit;

impl tilolang_runtime::Words for Toolkit {
    fn add(&self, catalogues: &[(String, String)]) {
        tilo_app_window::i18n::add_catalogues(catalogues);
    }

    fn add_used(&self, catalogues: &[(String, String)]) {
        tilo_app_window::i18n::add_shared_catalogues(catalogues);
    }

    fn word(&self, key: &str, args: &[(String, String)], source: &str) -> String {
        tilo_app_window::i18n::word(key, args, source)
    }

    fn revision(&self) -> u64 {
        tilo_app_window::i18n::revision()
    }
}

fn has(view: &ViewInstance, wanted: &str) -> bool {
    shown(view).iter().any(|text| text == wanted)
}

/// Every word the page shows.
fn shown(view: &ViewInstance) -> Vec<String> {
    crate::fixtures::texts_props(
        view,
        &[
            "value",
            "title",
            "label",
            "message",
            "action",
            "description",
        ],
    )
}

#[test]
fn the_window_lists_the_places_and_what_the_engine_holds() {
    let app = Installed::new(READING);
    let window = app.window();
    let words = shown(&window);
    for wanted in [
        "Containers",
        "Images",
        "Volumes",
        "Distrobox",
        "web-frontend",
        "build-runner",
    ] {
        assert!(
            words.iter().any(|text| text == wanted),
            "{wanted} shows: {words:?}"
        );
    }
    assert_eq!(
        words
            .iter()
            .filter(|text| text.as_str() == "Containers")
            .count(),
        2,
        "the window's title and the place name it: {words:?}"
    );
}

#[test]
fn a_chosen_container_shows_its_logs_with_their_severity() {
    let app = Installed::new(READING);
    let window = app.window_showing(&[("chosen", "9f3c1a7be4d2c0118af26b5d4e9f01a2")]);
    let words = shown(&window);
    for wanted in [
        "GET / 200",
        "WARN upstream slow",
        "ERROR upstream gone",
        "Error",
        "Warning",
    ] {
        assert!(
            words.iter().any(|text| text == wanted),
            "{wanted} shows: {words:?}"
        );
    }
}

#[test]
fn a_running_container_offers_stop_restart_and_pause() {
    let app = Installed::new(READING);
    let window = app.window_showing(&[("chosen", "9f3c1a7be4d2c0118af26b5d4e9f01a2")]);
    for wanted in ["Stop", "Restart", "Pause", "Remove"] {
        assert!(has(&window, wanted), "{wanted} shows");
    }
}

#[test]
fn a_stopped_container_offers_start() {
    let app = Installed::new(READING);
    let window = app.window_showing(&[("chosen", "e0b3a7c9f2d14e6b8c0a3f5d7e9b1c2d")]);
    assert!(has(&window, "Start"));
    assert!(!has(&window, "Stop"));
}

#[test]
fn the_usage_tab_shows_what_the_container_used() {
    let app = Installed::new(READING);
    let window = app.window_showing(&[
        ("chosen", "9f3c1a7be4d2c0118af26b5d4e9f01a2"),
        ("tab", "stats"),
    ]);
    let words = shown(&window);
    assert!(words.iter().any(|text| text == "Processor"), "{words:?}");
    assert!(words.iter().any(|text| text == "Received"), "{words:?}");
    assert!(words.iter().any(|text| text == "Processes"), "{words:?}");
}

#[test]
fn the_usage_tab_reads_memory_in_german() {
    let app = Installed::in_german(READING);
    let window = app.window_showing(&[
        ("chosen", "9f3c1a7be4d2c0118af26b5d4e9f01a2"),
        ("tab", "stats"),
    ]);
    assert!(has(&window, "18 MiB von 256 MiB"), "{:?}", shown(&window));
}

#[test]
fn the_details_tab_shows_ports_mounts_environment_and_labels() {
    let app = Installed::new(READING);
    let window = app.window_showing(&[
        ("chosen", "9f3c1a7be4d2c0118af26b5d4e9f01a2"),
        ("tab", "inspect"),
    ]);
    let words = shown(&window);
    for wanted in [
        "80/tcp",
        "8080",
        "/usr/share/nginx/html",
        "TZ",
        "io.tilo.cluster",
    ] {
        assert!(
            words.iter().any(|text| text == wanted),
            "{wanted} shows: {words:?}"
        );
    }
}

#[test]
fn the_images_place_shows_the_images_and_their_verbs() {
    let app = Installed::new(READING);
    let window = app.window_showing(&[("place", "images")]);
    let words = shown(&window);
    for wanted in [
        "docker.io/library/nginx:1.27-alpine",
        "Pull again",
        "Add a tag",
        "Pull an image",
    ] {
        assert!(
            words.iter().any(|text| text == wanted),
            "{wanted} shows: {words:?}"
        );
    }
}

#[test]
fn the_volumes_place_shows_the_volumes() {
    let app = Installed::new(READING);
    let window = app.window_showing(&[("place", "volumes")]);
    assert!(has(&window, "pgdata"));
    assert!(has(&window, "New volume"));
}

#[test]
fn the_distrobox_place_offers_each_box_its_shell() {
    let app = Installed::new(READING);
    let window = app.window_showing(&[("place", "distrobox")]);
    assert!(has(&window, "toolbox"));
    assert!(has(&window, "Enter"));
}

#[test]
fn a_computer_without_podman_says_so_and_how_to_try_again() {
    let app = Installed::new(MISSING);
    let window = app.window();
    let words = shown(&window);
    assert!(
        words.iter().any(|text| text == "Podman isn't available"),
        "{words:?}"
    );
    assert!(words.iter().any(|text| text == "Try again"), "{words:?}");
}

#[test]
fn the_draft_is_filled_a_field_at_a_time_and_creates_the_container() {
    let app = Installed::new(READING);
    for (field, text) in [
        ("name", "web"),
        ("image", "nginx:alpine"),
        ("ports", "8080:80"),
        ("env", "TZ=UTC"),
        ("volumes", "site:/usr/share/nginx/html"),
        ("command", "nginx -g 'daemon off;'"),
    ] {
        app.call(
            "fill",
            vec![app.root_value(), Value::text(field), Value::text(text)],
        );
    }
    app.call("create_container", vec![app.root_value()]);
    let asked = app.sent.asked_values("create");
    let Value::Ref(on) = &asked[0] else {
        panic!("the verb is called on a resource: {asked:?}")
    };
    assert_eq!(&*on.target, &reading(), "the verb is the reading's");
    let words: Vec<String> = asked[1..]
        .iter()
        .map(|value| match value {
            Value::Text(text) => text.clone(),
            other => panic!("a create argument is text, not {other:?}"),
        })
        .collect();
    assert_eq!(
        words,
        [
            "web",
            "nginx:alpine",
            "8080:80",
            "TZ=UTC",
            "site:/usr/share/nginx/html",
            "nginx -g 'daemon off;'",
        ]
    );
    // The form is cleared when the engine took the container.
    let draft = match app
        .host
        .runtime()
        .read(&app.root, "draft")
        .expect("the draft reads")
    {
        Value::Ref(r) => std::rc::Rc::unwrap_or_clone(r.target),
        other => panic!("the draft is a record, not {other:?}"),
    };
    assert_eq!(
        app.host
            .runtime()
            .read(&draft, "image")
            .expect("the image field"),
        Value::text("")
    );
}

#[test]
fn a_volume_is_made_and_removed_by_its_verbs() {
    let app = Installed::new(READING);
    app.call("make_volume", vec![app.root_value(), Value::text("cache")]);
    assert_eq!(
        app.sent.asked_values("create-volume")[1],
        Value::text("cache")
    );
    app.call(
        "prompt_run",
        vec![Value::text("remove-volume:cache"), Value::text("")],
    );
    assert_eq!(
        app.sent.asked_values("remove-volume")[1],
        Value::text("cache")
    );
}

#[test]
fn an_image_is_tagged_and_removed_by_its_verbs() {
    let app = Installed::new(READING);
    app.call(
        "tag_image",
        vec![
            app.root_value(),
            Value::text("nginx:alpine"),
            Value::text("web:edge"),
        ],
    );
    let tagged = app.sent.asked_values("tag");
    assert_eq!(tagged[1], Value::text("nginx:alpine"));
    assert_eq!(tagged[2], Value::text("web:edge"));
    app.call(
        "prompt_run",
        vec![Value::text("remove-image:nginx:alpine"), Value::text("")],
    );
    assert_eq!(
        app.sent.asked_values("remove-image")[1],
        Value::text("nginx:alpine")
    );
}

#[test]
fn a_container_is_removed_only_after_the_confirmation() {
    let app = Installed::new(READING);
    app.call(
        "confirm_run",
        vec![Value::text("container:9f3c1a7be4d2c0118af26b5d4e9f01a2")],
    );
    assert_eq!(
        app.sent.asked_values("remove")[1],
        Value::text("9f3c1a7be4d2c0118af26b5d4e9f01a2")
    );
}

#[test]
fn a_shell_opens_inside_the_container_and_a_distrobox() {
    let app = Installed::new(READING).with_engine();
    app.call(
        "open_shell",
        vec![Value::text("9f3c1a7be4d2c0118af26b5d4e9f01a2")],
    );
    app.call("enter_box", vec![Value::text("toolbox")]);
    assert_eq!(
        app.shells.0.borrow().clone(),
        [
            (
                "9f3c1a7be4d2c0118af26b5d4e9f01a2".to_owned(),
                "podman".to_owned()
            ),
            ("toolbox".to_owned(), "distrobox".to_owned()),
        ]
    );
}

#[test]
fn assert_number_keys_navigate_sections() {
    let app = Installed::new(READING);
    let window = app.window();
    // Each is a place of the window, on its number key, opened by its own address as the key,
    // search, a link and an agent open it.
    for (key, place) in [
        ("1", "containers"),
        ("2", "images"),
        ("3", "volumes"),
        ("4", "distrobox"),
    ] {
        let action = tilolang_tilo::publish::show_place_id(place);
        assert_eq!(app.key_of(&action), Some(key), "{action} is on {key}");
        assert!(
            window
                .show_place(place)
                .unwrap_or_else(|why| panic!("{key} runs: {why}")),
            "the window declares {place}"
        );
        assert_eq!(
            window.view_state("place"),
            Some(Value::text(place)),
            "{key} shows {place}"
        );
    }
    // `n` opens the form a new container is made in.
    assert_eq!(app.key_of("new_container_form"), Some("n"));
    window
        .invoke(&ActionRef::new(
            app.action_id("new_container_form"),
            vec![app.root_value()],
        ))
        .expect("n runs");
    assert_eq!(
        window.view_state("creating"),
        Some(Value::some(Value::Int(1))),
        "n opens the new-container form"
    );
}

#[test]
fn a_pull_runs_in_the_apps_engine_and_its_output_shows() {
    let app = Installed::new(READING).with_engine();
    app.call(
        "begin_pull",
        vec![app.root_value(), Value::text("nginx:alpine")],
    );
    let asked = app.pulls.asked.borrow().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].0, "so.tilo.containers");
    assert!(asked[0].1.starts_with("pull "), "{asked:?}");
    assert!(asked[0].1.contains("nginx:alpine"), "{asked:?}");

    app.moves(
        |handlers| handlers.progress.clone(),
        &record(
            "running",
            serde_json::json!({
                "lines": ["Copying blob nginx 2.2MB / 3.6MB"],
                "done": 2_202_009,
                "total": 3_565_158,
            }),
        ),
    );
    let window = app.window();
    assert!(
        has(&window, "Copying blob nginx 2.2MB / 3.6MB"),
        "{:?}",
        shown(&window)
    );
    assert!(
        has(&window, "Downloading layers: 2.2 MB of 3.6 MB"),
        "the pull says how much of its layers it has: {:?}",
        shown(&window)
    );
    // The engine names no whole for the layers it has fetched: it says how far it got.
    app.moves(
        |handlers| handlers.progress.clone(),
        &record(
            "running",
            serde_json::json!({
                "lines": ["Copying blob nginx 2.2MB"],
                "done": 2_202_009,
                "total": 0,
            }),
        ),
    );
    let window = app.window();
    assert!(
        has(&window, "Downloading layers: 2.2 MB so far"),
        "the pull says what it fetched where no whole is known: {:?}",
        shown(&window)
    );

    app.moves(
        |handlers| handlers.done.clone(),
        &record(
            "done",
            serde_json::json!({"lines": ["Copying blob nginx", "Done"]}),
        ),
    );
    let window = app.window();
    let words = shown(&window);
    assert!(words.iter().any(|text| text == "Done"), "{words:?}");
    assert!(
        words
            .iter()
            .any(|text| text == "The image is ready to create containers from."),
        "{words:?}"
    );
}

/// A German window reads a pull's progress in German: the sentence is the app's own message, its
/// sizes joined by the standard library's own words, so they read with a comma and with "von".
/// The sizes themselves changed with the shared formatter; the memory caption below is the test
/// that pins a string this series changes (`18 MiB von 256 MiB` from `18 MB von 268 MB`).
#[test]
fn a_pull_reads_in_german() {
    let app = Installed::in_german(READING).with_engine();
    app.call(
        "begin_pull",
        vec![app.root_value(), Value::text("nginx:alpine")],
    );
    app.moves(
        |handlers| handlers.progress.clone(),
        &record(
            "running",
            serde_json::json!({
                "lines": ["Copying blob nginx 2.2MB / 3.6MB"],
                "done": 2_202_009,
                "total": 3_565_158,
            }),
        ),
    );
    let words = shown(&app.window());
    assert!(
        words.iter().any(|text| text.contains("2,2 MB von 3,6 MB")),
        "a German window reads the pull's sizes joined in German: {words:?}"
    );
}

/// A computer whose engine is there and holds nothing.
const EMPTY: &str = r#"{
  "serving": true,
  "connection": "Podman 5.4, rootless",
  "live": true,
  "containers": [], "images": [], "volumes": [], "distroboxes": [],
  "pending": [], "problem": null
}"#;

/// The first node of `kind` in `view`.
fn of_kind<'a>(view: &'a ViewInstance, kind: &str) -> Option<&'a tilolang_runtime::UiNode> {
    fn walk<'a>(
        node: &'a tilolang_runtime::UiNode,
        kind: &str,
        found: &mut Option<&'a tilolang_runtime::UiNode>,
    ) {
        if node.kind == kind && found.is_none() {
            *found = Some(node);
        }
        for child in &node.children {
            walk(child, kind, found);
        }
    }
    let mut found = None;
    walk(view.tree(), kind, &mut found);
    found
}

/// The button labelled `label` in `view`.
fn button<'a>(view: &'a ViewInstance, label: &str) -> &'a tilolang_runtime::UiNode {
    fn walk<'a>(
        node: &'a tilolang_runtime::UiNode,
        label: &str,
        found: &mut Option<&'a tilolang_runtime::UiNode>,
    ) {
        if node.kind == "ui.Button" && node.props.get("label") == Some(&Value::text(label)) {
            *found = Some(node);
        }
        for child in &node.children {
            walk(child, label, found);
        }
    }
    let mut found = None;
    walk(view.tree(), label, &mut found);
    found.unwrap_or_else(|| panic!("no {label} button: {:?}", shown(view)))
}

#[test]
fn what_the_images_and_volumes_take_is_one_sentence() {
    let app = Installed::new(READING);
    let images = app.window_showing(&[("place", "images")]);
    assert!(
        has(&images, "One image uses 50 MB of disk space."),
        "{:?}",
        shown(&images)
    );
    let volumes = app.window_showing(&[("place", "volumes")]);
    assert!(
        has(&volumes, "1 of 1 volumes is in use."),
        "{:?}",
        shown(&volumes)
    );
    // Each empty place says what makes the first one.
    let app = Installed::new(EMPTY);
    for (place, hint) in [
        (
            "containers",
            "Create a container from an image to run it here.",
        ),
        ("images", "Pull an image to create containers from it."),
        (
            "volumes",
            "A volume keeps a container's data when the container is removed.",
        ),
        ("distrobox", "Create a box with distrobox to run it here."),
    ] {
        let window = app.window_showing(&[("place", place)]);
        assert!(has(&window, hint), "{place}: {:?}", shown(&window));
    }
}

#[test]
fn removing_a_container_says_its_volumes_stay() {
    let app = Installed::new(READING);
    let mut window = app.window_showing(&[
        ("place", "containers"),
        ("chosen", "9f3c1a7be4d2c0118af26b5d4e9f01a2"),
    ]);
    let remove = button(&window, "Remove");
    window
        .fire(&remove.key, "press")
        .expect("the removal asks first");
    window.poll_patches().expect("the window answers");
    let words = shown(&window);
    assert!(
        words.iter().any(|text| text == "Remove this container?"),
        "{words:?}"
    );
    assert!(
        words.iter().any(|text| text
            == "The container and the changes made inside it are deleted. Its volumes stay."),
        "{words:?}"
    );
}

#[test]
fn a_stopped_pull_says_what_it_left() {
    let app = Installed::new(READING).with_engine();
    app.call(
        "begin_pull",
        vec![app.root_value(), Value::text("nginx:alpine")],
    );
    let mut window = app.window_showing(&[("place", "containers")]);
    let banner = of_kind(&window, "ui.Banner").expect("the pull shows as a banner");
    assert_eq!(
        banner.props.get("action"),
        Some(&Value::text("Stop this pull")),
        "the banner offers the way to stop it"
    );
    window.fire(&banner.key, "act").expect("the pull stops");
    window.poll_patches().expect("the window answers");
    let words = shown(&window);
    assert!(
        words
            .iter()
            .any(|text| text == "Stopped. What had been fetched stays in the image store."),
        "{words:?}"
    );
}
