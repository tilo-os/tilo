use super::*;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use tilo_test_env::SpawnUnderEnvLock as _;

fn request(dir: PathBuf) -> NewAppRequest {
    NewAppRequest {
        name: Some("reading-list".into()),
        app_id: None,
        title: None,
        template: Some(Template::Starter),
        carries_rust: false,
        directory: Some(dir),
        ui_path: None,
        sdk_git: None,
        sdk_rev: None,
        sdk_version: None,
        dry_run: false,
    }
}

/// A native app crate the crate-build tests take a copy of: the shape a Rust app has, kept as a
/// fixture now that `tilolang new` writes a tilolang package carrying its own crate instead.
struct Scaffold {
    temp: tempfile::TempDir,
}

impl Scaffold {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        write_fixture_app(&temp.path().join("scaffold"));
        Self { temp }
    }

    /// The scaffold's files and directories, with their permissions, at `destination`, which
    /// does not exist yet.
    fn copy_to(&self, destination: &Path) {
        assert_eq!(
            destination.parent().and_then(Path::parent),
            self.temp.path().parent(),
            "{} must lie as deep as the scaffold for its SDK path to be the scaffold's",
            destination.display()
        );
        copy_tree(&self.temp.path().join("scaffold"), destination);
    }
}

/// Write a native app crate at `destination`: the app a Rust app's packaging, dev loop and
/// surface checks build and read, without the SDK checkout's workspace.
fn write_fixture_app(destination: &Path) {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("checkout root");
    let ui = relative_path(destination, &checkout.join("crates/sdk/tilo-app"));
    let runtime = relative_path(destination, &checkout.join("crates/sdk/runtime-dylib"));
    for directory in ["src", "locales", "tests", "ui"] {
        std::fs::create_dir_all(destination.join(directory)).unwrap();
    }
    std::fs::write(
        destination.join("Cargo.toml"),
        format!(
            "[package]\nname = \"reading-list\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\nlicense = \"AGPL-3.0-only\"\n\n[lib]\nname = \"reading_list\"\npath = \"src/lib.rs\"\n\n[[bin]]\nname = \"reading-list\"\npath = \"src/main.rs\"\n\n[features]\nthin = [\"dep:runtime-dylib\"]\n\n[dependencies]\nui = {{ package = \"tilo-app\", path = {ui:?} }}\nruntime-dylib = {{ path = {runtime:?}, optional = true }}\n",
        ),
    )
    .unwrap();
    std::fs::write(destination.join("src/lib.rs"), FIXTURE_APP_LIB).unwrap();
    std::fs::write(
        destination.join("src/main.rs"),
        "ui::main!(reading_list::App);\n",
    )
    .unwrap();
    std::fs::write(
        destination.join("src/locales.rs"),
        locale_registry(&["en-US".to_owned()]),
    )
    .unwrap();
    std::fs::write(destination.join("locales/en-US.ftl"), FIXTURE_CATALOG).unwrap();
    std::fs::write(
        destination.join("tests/headless-actions.json"),
        FIXTURE_HEADLESS,
    )
    .unwrap();
    std::fs::write(
        destination.join("surface.toml"),
        FIXTURE_SURFACE.replace("generated.", "local.dev.reading.list."),
    )
    .unwrap();
    std::fs::write(destination.join("tilo-app.toml"), FIXTURE_MANIFEST).unwrap();
}

const FIXTURE_APP_LIB: &str = r#"//! Reading List application.

/// The application id.
pub const APP_ID: &str = "local.dev.reading-list";
/// The window and launcher title.
pub const APP_TITLE: &str = "Reading List";

pub mod locales;

use ui::prelude::*;

/// The app's state.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Greeting {
    pub name: String,
}

#[resource(kind = "local.dev.reading.list.greeting")]
impl Greeting {
    #[action]
    pub fn clear(&mut self) {
        self.name.clear();
    }
}

fn greeting(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        crate::locales::CATALOG.t("starter-greeting-empty")
    } else {
        crate::locales::CATALOG.t_args("starter-greeting", &[("name", name.into())])
    }
}

pub struct App;

impl ResourceApp for App {
    type Resource = Greeting;
    const ID: &'static str = crate::APP_ID;
    const TITLE: &'static str = crate::APP_TITLE;

    fn catalog() -> Option<&'static ui::i18n::EmbeddedCatalog> {
        Some(&crate::locales::CATALOG)
    }

    fn view(cx: &mut ViewCx<Greeting>) -> Element {
        let name = cx
            .input(cx.paths().name)
            .with_id("name-input")
            .with_placeholder("starter-name-placeholder");
        let message = cx.text(|state| greeting(&state.name)).with_id("greeting");
        let clear = cx.button("starter-clear", Greeting::CLEAR.invoke());
        Box::new(ui::column![
            Text::new("starter-title").with_role(TextRole::Title),
            labeled_field("starter-name-label", name),
            message,
            clear,
        ])
    }
}

ui::dev_reload_entry!(App);
"#;

const FIXTURE_CATALOG: &str = r"starter-title = Hello
starter-name-label = Your name
starter-name-placeholder = Type your name
starter-greeting = Hello, { $name }!
starter-greeting-empty = Who should we greet?
starter-clear = Clear

## History: how each change reads in the app's history, looked up as
## <app>-<action> for a verb and <app>-<type>-<field> for an edit.

generated-clear = Cleared the name
generated-greeting-name = Edited the name

## Actions: what the record and each of its actions are called, looked up as
## <kind>-<action>, the kind with its dots as dashes.

generated-greeting = Greeting
generated-greeting-clear = Forget the name
";

const FIXTURE_HEADLESS: &str = r#"[
  {"perform": {"target": "name-input", "action": "set_value", "value": "Ada"}},
  {"perform": {"target": "name-input", "action": "focus"}},
  {"expect": {"target": "name-input", "role": "text_input", "value": "Ada", "focused": true}},
  {"expect": {"target": "greeting", "role": "static_text", "name_contains": "Ada"}}
]
"#;

const FIXTURE_SURFACE: &str = r#"# Written by `tilolang surface`; review changes like an API change.

format = 2

[[resources]]
kind = "generated.greeting"
label = "Greeting"
version = 1
fields = [
  { path = "name", type = "text" },
]

[[resources.verbs]]
id = "clear"
kind = "undoable"

[[resources.verbs]]
id = "type"
kind = "undoable"
"#;

const FIXTURE_MANIFEST: &str = r#"[package]
id = "local.dev.reading-list"
name = "Reading List"
category = "Utility"
version = "0.1.0"
kind = "app"
runtime = "tilo-runtime/2026.07"

[package.isa]
x86_64 = "v3"
aarch64 = "aarch64"

[resources]
kinds = ["local.dev.reading.list.greeting"]

[publisher]
identity = "ed25519:0000000000000000000000000000000000000000000000000000000000000000"
signature = ""

[sandbox]
namespaces = ["user", "pid", "uts", "ipc", "mount"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[sandbox.portals]

[sandbox.services]

[entrypoint]
bin = "bin/reading-list"
type = "gui"
splash-budget = 250

[providers]
mime = []
ext = []
"#;

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        assert!(!kind.is_symlink(), "{}", entry.path().display());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
    std::fs::set_permissions(to, std::fs::metadata(from).unwrap().permissions()).unwrap();
}

#[test]
fn scenario_build_gets_the_callers_environment() {
    let temp = tempfile::tempdir().unwrap();
    let test_environment = temp.path().join("test-environment");
    std::fs::create_dir(&test_environment).unwrap();
    std::fs::write(
        test_environment.join("build-environment"),
        b"HOME=/caller/home\0PATH=/caller/bin\0TILO_FONT_ASSET_CACHE=/caller/fonts\0",
    )
    .unwrap();
    let plan = ScenarioSuitePlan {
        app_dir: temp.path().to_path_buf(),
        build: CargoPlan {
            app_dir: temp.path().to_path_buf(),
            program: OsString::from("cargo"),
            args: Vec::new(),
        },
        bin: None,
        artifact_dir: None,
        cases: Vec::new(),
    };
    let environment = |plan: &ScenarioSuitePlan| {
        plan.build_command()
            .get_envs()
            .map(|(name, value)| (name.to_owned(), value.map(OsStr::to_owned)))
            .collect::<BTreeMap<_, _>>()
    };

    // Outside a test environment the build inherits the caller's.
    {
        let mut env = tilo_test_env::ScopedEnv::new();
        env.remove("TILO_TEST_ENVIRONMENT");
        assert!(environment(&plan).is_empty());
    }

    // Inside one it carries the written build environment, and none of the
    // values the test environment added: no fresh HOME or XDG tree, no test
    // marker, no audio endpoint or its PID.
    {
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("TILO_TEST_ENVIRONMENT", &test_environment);
        for name in [
            "HOME",
            "TMPDIR",
            "XDG_RUNTIME_DIR",
            "TILO_HEADLESS_AUDIO_PID",
            "PULSE_SERVER",
        ] {
            env.set(name, format!("/test-environment/{name}"));
        }
        let build = environment(&plan);
        assert_eq!(
            build
                .keys()
                .map(|name| name.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            ["HOME", "PATH", "TILO_FONT_ASSET_CACHE"]
        );
        assert_eq!(
            build.get(OsStr::new("HOME")),
            Some(&Some(OsString::from("/caller/home")))
        );
        assert_eq!(
            build.get(OsStr::new("TILO_FONT_ASSET_CACHE")),
            Some(&Some(OsString::from("/caller/fonts")))
        );
    }

    // A value may hold a newline: only the terminating NUL separates entries.
    assert_eq!(
        parse_environment(b"A=one\ntwo\0B=\0"),
        [
            (OsString::from("A"), OsString::from("one\ntwo")),
            (OsString::from("B"), OsString::from("")),
        ]
    );
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one scenario test: each phase is a former standalone test kept verbatim as a scoped block"
)]
fn locale_catalogs_sync_without_losing_translations() {
    let starter = Scaffold::new();
    {
        let source = parse_fluent_catalog(
                "title = Hello\n    .aria-label = Greeting\nbutton = Submit\ncount = { $count ->\n    [one] One\n   *[other] { NUMBER($count) }\n}\n-term = Brand\n",
            )
            .unwrap();
        let translation = parse_fluent_catalog(
            "title = Hallo\n    .tooltip = Hinweis\ncount = { $total }\nstale = Alt\n-term = Marke\n",
        )
        .unwrap();
        assert_eq!(
            fluent_contract_drift(&source, &translation),
            [
                "missing button",
                "count variables are $total instead of $count",
                "missing title.aria-label",
                "stale title.tooltip",
                "stale stale",
            ]
        );
    }

    {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("reading-list");
        starter.copy_to(&app);

        let translation_path = app.join("locales/de-DE.ftl");
        let translation = std::fs::read_to_string(app.join("locales/en-US.ftl"))
            .unwrap()
            .replace("starter-title = Hello", "starter-title = Meine Tilo-App")
            .replace(
                "starter-greeting = Hello, { $name }!",
                "starter-greeting = Hallo, { $benutzer }!",
            );
        std::fs::write(&translation_path, format!("{translation}obsolete = Alt\n")).unwrap();
        std::fs::write(
            app.join("src/locales.rs"),
            locale_registry(&["de-DE".into(), "en-US".into()]),
        )
        .unwrap();

        let source_path = app.join("locales/en-US.ftl");
        let mut source = std::fs::read_to_string(&source_path).unwrap();
        source.push_str(
                "settings-title = Settings for { $account }\n    .aria-label = Settings for { $account }\n-brand = Tilo\n",
            );
        std::fs::write(&source_path, source).unwrap();

        let preserved = sync_locale_catalogs(&LocaleSyncRequest {
            start: app.clone(),
            locale: Some("de-DE".into()),
            prune: false,
            reset_variables: false,
            dry_run: false,
        })
        .unwrap();
        assert_eq!(preserved.checked, ["de-DE"]);
        // The registry names the catalogs, not their messages, so a catalog
        // that grew a message leaves it alone.
        assert_eq!(
            preserved.files.as_slice(),
            std::slice::from_ref(&translation_path)
        );
        assert!(
            preserved
                .unresolved
                .iter()
                .any(|difference| difference.contains("$benutzer instead of $name"))
        );
        assert!(
            preserved
                .unresolved
                .iter()
                .any(|difference| difference.contains("stale obsolete"))
        );
        let synchronized = std::fs::read_to_string(&translation_path).unwrap();
        assert!(synchronized.contains("starter-title = Meine Tilo-App"));
        assert!(synchronized.contains("starter-greeting = Hallo, { $benutzer }!"));
        assert!(synchronized.contains("settings-title = Settings for { $account }"));
        assert!(synchronized.contains(".aria-label = Settings for { $account }"));
        assert!(synchronized.contains("-brand = Tilo"));
        assert!(synchronized.contains("obsolete = Alt"));

        let before_dry_run = std::fs::read(&translation_path).unwrap();
        let preview = sync_locale_catalogs(&LocaleSyncRequest {
            start: app.clone(),
            locale: None,
            prune: true,
            reset_variables: true,
            dry_run: true,
        })
        .unwrap();
        assert_eq!(
            preview.files.as_slice(),
            std::slice::from_ref(&translation_path)
        );
        assert!(preview.unresolved.is_empty());
        assert_eq!(std::fs::read(&translation_path).unwrap(), before_dry_run);

        let resolved = sync_locale_catalogs(&LocaleSyncRequest {
            start: app.clone(),
            locale: None,
            prune: true,
            reset_variables: true,
            dry_run: false,
        })
        .unwrap();
        assert!(resolved.unresolved.is_empty());
        let synchronized = std::fs::read_to_string(&translation_path).unwrap();
        assert!(synchronized.contains("starter-title = Meine Tilo-App"));
        assert!(synchronized.contains("starter-greeting = Hello, { $name }!"));
        assert!(!synchronized.contains("obsolete"));
        let report = doctor_app(&app).unwrap();
        assert!(report.is_ready(), "{}", report.summary());
        assert!(report.checks.iter().any(|check| {
            check.label == "locale contract"
                && check.status == DoctorStatus::Pass
                && check.detail.contains("de-DE")
        }));
    }

    {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("reading-list");
        starter.copy_to(&app);
        let source = std::fs::read_to_string(app.join("locales/en-US.ftl")).unwrap();
        for locale in ["de", "fr"] {
            std::fs::write(app.join(format!("locales/{locale}.ftl")), &source).unwrap();
        }
        let source_path = app.join("locales/en-US.ftl");
        let mut source = std::fs::read_to_string(&source_path).unwrap();
        source.push_str("new-unit = New\n");
        std::fs::write(source_path, source).unwrap();
        let de_path = app.join("locales/de.ftl");
        let de_before = std::fs::read(&de_path).unwrap();
        std::fs::write(app.join("locales/fr.ftl"), "broken = { $value\n").unwrap();

        let error = sync_locale_catalogs(&LocaleSyncRequest {
            start: app,
            locale: None,
            prune: false,
            reset_variables: false,
            dry_run: false,
        })
        .unwrap_err();
        assert!(error.to_string().contains("fr.ftl"), "{error:#}");
        assert_eq!(
            std::fs::read(de_path).unwrap(),
            de_before,
            "a later parse failure must prevent earlier catalog publication"
        );
    }
}

#[test]
fn new_apps_are_created_whole() {
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        let outcome = create_app(request(destination.clone())).expect("create app");
        assert_eq!(outcome.app_id, "local.dev.reading-list");
        for relative in &outcome.files {
            assert!(
                destination.join(relative).is_file(),
                "missing {}",
                relative.display()
            );
        }
        let app = std::fs::read_to_string(destination.join("app.tl")).expect("app.tl");
        assert!(app.starts_with("app local.dev.reading-list "), "{app}");
        assert!(std::fs::read_to_string(destination.join("README.md")).is_ok());
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("scripted-app");
        let mut req = request(destination.clone());
        req.name = Some("scripted-app".into());
        req.ui_path = None;

        let outcome = create_app_from(temp.path(), req).expect("create app");

        assert_eq!(outcome.destination, destination);
        assert!(destination.join("app.tl").is_file());
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let ui = temp.path().join("crates/ui/ui-core");
        std::fs::create_dir_all(&ui).unwrap();
        std::fs::write(ui.join("Cargo.toml"), "[workspace]\n").unwrap();

        assert_eq!(
            ui_dir_from_ancestor(&temp.path().join("target/debug/tilolang")),
            Some(ui)
        );
    }
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one scenario test: each phase is a former standalone test kept verbatim as a scoped block"
)]
fn the_interactive_wizard_retries_declines_and_cancels_cleanly() {
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        let mut req = request(destination.clone());
        req.name = None;
        req.title = None;
        req.app_id = None;
        req.template = None;
        let mut input = std::io::Cursor::new(
            b"Bad Name\nreading-list\n\nbad-id\norg.example.reading-list\n10\n3\n\n".to_vec(),
        );
        let mut output = Vec::new();

        let outcome = create_app_interactive_with(req, &mut input, &mut output, true).unwrap();
        assert_eq!(outcome.package_name, "reading-list");
        assert_eq!(outcome.app_id, "org.example.reading-list");
        assert!(destination.join("app.tl").is_file());
        let app = std::fs::read_to_string(destination.join("app.tl")).unwrap();
        assert!(app.starts_with("app org.example.reading-list "), "{app}");
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("notes");
        let mut req = request(destination.clone());
        req.name = None;
        req.title = None;
        req.app_id = None;
        req.template = None;
        let mut input = std::io::Cursor::new(b"notes\n\n\n1\nmaybe\nno\n".to_vec());
        let mut output = Vec::new();

        let error = create_app_interactive_with(req, &mut input, &mut output, true).unwrap_err();

        assert_eq!(error.to_string(), "app creation cancelled");
        assert!(!destination.exists());
        let transcript = String::from_utf8(output).unwrap();
        assert!(transcript.contains("Review:"));
        assert!(transcript.contains("answer `yes` or `no`"));
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let mut req = request(temp.path().join("cancelled"));
        req.name = None;
        let mut input = std::io::Cursor::new(Vec::<u8>::new());
        let mut output = Vec::new();
        let error = create_app_interactive_with(req, &mut input, &mut output, true).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("input ended while reading Package name"),
            "{error:#}"
        );
        assert!(!temp.path().join("cancelled").exists());
    }
}

#[test]
fn creation_inputs_are_validated_and_printed_safely() {
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("preview");
        let mut req = request(destination.clone());
        req.dry_run = true;
        let outcome = create_app(req).expect("preview app");
        assert!(outcome.dry_run);
        assert!(!destination.exists());
        assert_eq!(outcome.files.len(), 2);
        assert!(outcome.files.contains(&PathBuf::from("app.tl")));
        assert!(outcome.files.contains(&PathBuf::from("README.md")));
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let lone = temp.path().join("lone");
        let outcome = create_app(request(lone.clone())).expect("create app");
        assert!(outcome.git_initialized);
        assert!(lone.join(".git").is_dir());
        assert!(outcome.summary().contains("git repository"));

        let nested = lone.join("nested");
        let outcome = create_app(request(nested.clone())).expect("create nested app");
        assert!(
            !outcome.git_initialized,
            "an app inside a repository joins it"
        );
        assert!(!nested.join(".git").exists());
    }

    {
        let outcome = CreateOutcome {
            destination: PathBuf::from("/tmp/O'Reilly app"),
            package_name: "reading-list".into(),
            app_id: "org.example.reading-list".into(),
            files: Vec::new(),
            dry_run: false,
            sdk: None,
            git_initialized: false,
        };
        let summary = outcome.summary();
        assert!(summary.contains("tilolang check '/tmp/O'\\''Reilly app'"));
        assert!(summary.contains("tilolang dev '/tmp/O'\\''Reilly app'"));
        assert!(summary.contains("Start developing:"));
        assert!(summary.contains("Verify everything:"));
        assert!(summary.contains("tilolang --help"));
    }

    {
        for name in ["BadName", "-leading", "two--hyphens", "with space", ""] {
            assert!(validate_package_name(name).is_err(), "accepted {name:?}");
        }
    }

    {
        assert_eq!(
            relative_path(
                Path::new("/repo/apps/demo"),
                Path::new("/repo/crates/ui/ui-core")
            ),
            PathBuf::from("../../crates/ui/ui-core")
        );
    }

    {
        for (number, template) in (1..).zip(Template::ALL) {
            assert_eq!(parse_template(template.name()).unwrap(), template);
            assert_eq!(parse_template(&format!(" {number} ")).unwrap(), template);
        }
        assert_eq!(parse_template("Collection").unwrap(), Template::Collection);
        assert!(parse_template("0").is_err());
        assert!(parse_template("5").is_err());
        assert!(parse_template("dashboard").is_err());
        let retired = parse_template("list").unwrap_err().to_string();
        assert!(retired.contains("--from-example virtual-list"), "{retired}");
    }
}

tilo_test_env::scenario! {
    fn new_refuses_invalid_names_ids_and_destinations;

    phase package_names_and_app_ids_are_held_to_every_rule;
    // Every rule of a package name and of an app id, a row each: the name becomes a directory and a
    // crate and the id a namespace, so what passes here is written to disk.
    {
        for (name, valid) in [
            ("a", true),
            ("reading-list", true),
            ("app2", true),
            ("a-1-b", true),
            ("trailing-", false),
            ("2fast", false),
            ("snake_case", false),
            ("caf\u{e9}", false),
            ("dotted.name", false),
            ("nested/name", false),
            ("..", false),
        ] {
            let expected = if valid {
                Ok(())
            } else {
                Err(format!(
                    "invalid package name {name:?}; use lowercase ASCII letters, digits, and single hyphens"
                ))
            };
            assert_eq!(
                validate_package_name(name).map_err(|error| error.to_string()),
                expected,
                "{name:?}"
            );
            // A name that passes gets a default id that passes too, in and out of the workspace.
            if valid {
                for in_checkout in [false, true] {
                    let id = default_app_id(name, in_checkout);
                    assert!(validate_app_id(&id).is_ok(), "{name:?} gets {id:?}");
                }
            }
        }
        assert_eq!(default_app_id("a-1-b", false), "local.dev.a-1-b");
        assert_eq!(default_app_id("a-1-b", true), "so.tilo.a-1-b");

        for (id, valid) in [
            ("local.dev.reading-list", true),
            ("so.tilo.notes", true),
            ("org.example.team.app2", true),
            ("", false),
            ("bad-id", false),
            ("two.parts", false),
            ("empty..part", false),
            ("trailing.dot.", false),
            (".leading.dot", false),
            ("org.example.two words", false),
            ("org.example.snake_case", false),
            ("org.example.nested/name", false),
        ] {
            let expected = if valid {
                Ok(())
            } else {
                Err(format!(
                    "invalid app id {id:?}; use at least three dot-separated DNS-style components"
                ))
            };
            assert_eq!(
                validate_app_id(id).map_err(|error| error.to_string()),
                expected,
                "{id:?}"
            );
        }
    }

    phase a_destination_that_is_taken_or_climbs_is_refused_and_left_as_it_was;
    // The three destinations `new` refuses, each with its own error, as a preview and for real,
    // and none of them touched.
    {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("file");
        std::fs::write(&file, "kept").unwrap();
        let taken = temp.path().join("taken");
        std::fs::create_dir(&taken).unwrap();
        std::fs::write(taken.join("notes.txt"), "kept").unwrap();
        let climbing = taken.join("../climbing");
        for (destination, expected) in [
            (
                &file,
                format!(
                    "destination {} already exists and is not a directory",
                    file.display()
                ),
            ),
            (
                &taken,
                format!("destination {} is not empty", taken.display()),
            ),
            (
                &climbing,
                format!("destination must not contain `..`: {}", climbing.display()),
            ),
        ] {
            for dry_run in [true, false] {
                let mut new_app = request(destination.clone());
                new_app.dry_run = dry_run;
                let error = create_app(new_app).unwrap_err();
                assert_eq!(error.to_string(), expected, "dry run: {dry_run}");
            }
        }
        let entries = |dir: &Path| {
            let mut names: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        assert_eq!(entries(temp.path()), ["file", "taken"]);
        assert_eq!(entries(&taken), ["notes.txt"]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "kept");
        assert_eq!(
            std::fs::read_to_string(taken.join("notes.txt")).unwrap(),
            "kept"
        );
    }
}

#[test]
fn each_template_renders_a_tilolang_package() {
    for template in Template::ALL {
        let tl = AppSpec {
            package_name: "demo".into(),
            title: "Demo".into(),
            app_id: "so.tilo.demo".into(),
            sdk: None,
            template,
            carries_rust: false,
        };
        let files = render(&tl).expect("render a tilolang package");
        assert_eq!(
            files
                .iter()
                .map(|(path, _)| path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("app.tl"), Path::new("README.md")],
            "{}",
            template.name()
        );
        let source = &files[0].1;
        assert!(
            source.starts_with("app so.tilo.demo "),
            "{}: {source}",
            template.name()
        );
        assert!(
            files[1].1.starts_with("# Demo\n"),
            "{} rereads its title",
            template.name()
        );
    }
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one scenario test: each phase is a former standalone test kept verbatim as a scoped block"
)]
fn app_task_plans_are_scoped_to_the_app_and_guarded_by_doctor() {
    let starter = Scaffold::new();
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let discovered = resolve_ui_dir(temp.path(), None, None).expect("discovered toolkit");
        assert!(discovered.join("Cargo.toml").is_file());

        let error = resolve_ui_dir(temp.path(), None, Some(Path::new("missing-ui"))).unwrap_err();
        assert!(error.to_string().contains("does not contain Cargo.toml"));

        let ui = temp.path().join("toolkit-ui");
        std::fs::create_dir(&ui).expect("ui dir");
        std::fs::write(ui.join("Cargo.toml"), "[package]\nname='ui'\n").expect("manifest");
        assert_eq!(
            resolve_ui_dir(temp.path(), None, Some(Path::new("toolkit-ui"))).unwrap(),
            ui.canonicalize().unwrap()
        );
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        starter.copy_to(&destination);
        let descendant = destination.join("src/lib.rs");
        let forwarded = vec![OsString::from("--shots"), OsString::from("preview.png")];

        let plan = plan_app_task(&descendant, AppTask::Run, &forwarded).expect("run plan");
        assert_eq!(plan.app_dir, destination.canonicalize().unwrap());
        assert_eq!(
            plan.args,
            vec![
                OsString::from("run"),
                OsString::from("--manifest-path"),
                destination.join("Cargo.toml").into_os_string(),
                OsString::from("--"),
                OsString::from("--shots"),
                OsString::from("preview.png"),
            ]
        );

        let test = plan_app_task(&destination, AppTask::Test, &[]).expect("test plan");
        assert_eq!(test.args[0], "test");
        assert!(!test.args.iter().any(|arg| arg == "--"));

        // An app with sample data behind `samples` runs with it on.
        let manifest = destination.join("Cargo.toml");
        let source = std::fs::read_to_string(&manifest)
            .expect("manifest")
            .replacen("[features]\n", "[features]\nsamples = []\n", 1);
        std::fs::write(&manifest, source).expect("manifest with samples");
        let plan = plan_app_task(&destination, AppTask::Run, &forwarded).expect("run plan");
        assert_eq!(
            plan.args[3..5],
            [OsString::from("--features"), OsString::from("samples")]
        );
        let test = plan_app_task(&destination, AppTask::Test, &[]).expect("test plan");
        assert!(!test.args.iter().any(|arg| arg == "samples"));
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        starter.copy_to(&destination);
        let forwarded = [OsString::from("--nocapture")];

        let plan = plan_app_quality(
            &destination.join("src/lib.rs"),
            &forwarded,
            AppFormatMode::Check,
        )
        .expect("quality plan");
        let manifest = destination.join("Cargo.toml").into_os_string();
        assert_eq!(
            plan.format.args,
            [
                OsString::from("fmt"),
                OsString::from("--manifest-path"),
                manifest.clone(),
                OsString::from("--package"),
                OsString::from("reading-list"),
                OsString::from("--check"),
            ]
        );
        assert_eq!(
            plan.clippy.args,
            [
                OsString::from("clippy"),
                OsString::from("--manifest-path"),
                manifest.clone(),
                OsString::from("--package"),
                OsString::from("reading-list"),
                OsString::from("--all-targets"),
                OsString::from("--no-deps"),
                OsString::from("--"),
                OsString::from("-D"),
                OsString::from("warnings"),
            ]
        );
        assert_eq!(
            plan.test.args,
            [
                OsString::from("test"),
                OsString::from("--manifest-path"),
                manifest,
                OsString::from("--package"),
                OsString::from("reading-list"),
                OsString::from("--"),
                OsString::from("--nocapture"),
            ]
        );

        let fix = plan_app_quality(&destination, &[], AppFormatMode::Apply).expect("fix plan");
        assert_eq!(
            fix.format.args,
            [
                OsString::from("fmt"),
                OsString::from("--manifest-path"),
                destination.join("Cargo.toml").into_os_string(),
                OsString::from("--package"),
                OsString::from("reading-list"),
            ]
        );
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        starter.copy_to(&destination);
        let host = PackageArch::host().expect("an x86_64 or aarch64 host");
        for platform in [PackagePlatform::Tilo, PackagePlatform::Linux] {
            assert_eq!(
                plan_platform_clippy(&destination, platform, None).expect("host plan"),
                None,
                "{platform:?} on this machine is the host build"
            );
        }
        let other = match host {
            PackageArch::X86_64 => PackageArch::Aarch64,
            PackageArch::Aarch64 => PackageArch::X86_64,
        };
        let cross = plan_platform_clippy(&destination, PackagePlatform::Linux, Some(other))
            .expect("cross plan")
            .expect("another architecture is linted");
        assert_eq!(
            cross.args,
            [
                OsString::from("clippy"),
                OsString::from("--manifest-path"),
                destination.join("Cargo.toml").into_os_string(),
                OsString::from("--package"),
                OsString::from("reading-list"),
                OsString::from("--target"),
                OsString::from(format!("{}-unknown-linux-gnu", other.as_str())),
                OsString::from("--no-deps"),
                OsString::from("--"),
                OsString::from("-D"),
                OsString::from("warnings"),
            ]
        );
        let windows = plan_platform_clippy(&destination, PackagePlatform::Windows, None)
            .expect("windows plan")
            .expect("windows is not the host");
        assert!(windows.args.contains(&OsString::from(format!(
            "{}-pc-windows-msvc",
            host.as_str()
        ))));
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        std::fs::write(
            temp.path().join("Cargo.toml"),
            "[package]\nname='broken'\nversion='0.1.0'\n",
        )
        .expect("manifest");

        let error = plan_app_task(temp.path(), AppTask::Run, &[]).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("app preflight failed"), "{message}");
        assert!(message.contains("missing dependency `ui`"), "{message}");
        assert!(message.contains("tilo-app.toml"), "{message}");
    }
}

#[test]
fn shot_and_inspection_plans_are_built_strictly() {
    let starter = Scaffold::new();
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("gallery");
        starter.copy_to(&destination);

        let plan = plan_app_shot(
            &destination.join("src"),
            ShotRequest {
                output: PathBuf::from("artifacts/dark.png"),
                viewport: Some((1440, 900)),
                scenario: Some("populated".into()),
                forwarded: vec![OsString::from("--theme"), OsString::from("dark")],
            },
        )
        .expect("shot plan");

        assert_eq!(
            &plan.args[3..],
            [
                OsString::from("--"),
                OsString::from("--shots"),
                OsString::from("artifacts/dark.png"),
                OsString::from("--viewport"),
                OsString::from("1440x900"),
                OsString::from("--scenario"),
                OsString::from("populated"),
                OsString::from("--theme"),
                OsString::from("dark"),
            ]
        );
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("inspector");
        starter.copy_to(&destination);
        let actions = destination.join("tests/actions.json");
        std::fs::write(
            &actions,
            r#"[{"perform":{"target":"name-input","action":"set_value","value":"Ada"}}]"#,
        )
        .expect("actions file");

        let plan = plan_app_inspection(
            &destination.join("src/lib.rs"),
            InspectRequest {
                output: PathBuf::from("artifacts/inspect.json"),
                viewport: Some((1280, 800)),
                actions: Some(PathBuf::from("tests/actions.json")),
                dump: Some(PathBuf::from("artifacts/state.json")),
                targets: Some(PathBuf::from("artifacts/targets.json")),
                audit: true,
                audit_report: Some(PathBuf::from("artifacts/audit.json")),
            },
        )
        .expect("inspection plan");

        assert_eq!(plan.args[3], "--");
        assert_eq!(plan.args[4], "--headless-drive");
        let payload: serde_json::Value =
            serde_json::from_str(plan.args[5].to_str().expect("inspection payload is UTF-8"))
                .expect("inspection payload JSON");
        assert_eq!(payload["inspect"], "artifacts/inspect.json");
        assert_eq!(payload["viewport"], serde_json::json!([1280, 800]));
        assert_eq!(payload["dump"], "artifacts/state.json");
        assert_eq!(payload["targets"], "artifacts/targets.json");
        assert_eq!(payload["audit"], true);
        assert_eq!(payload["audit_report"], "artifacts/audit.json");
        assert_eq!(payload["actions"].as_array().map(Vec::len), Some(1));
        assert_eq!(payload["actions"][0]["perform"]["target"], "name-input");
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("inspector");
        starter.copy_to(&destination);
        let actions = temp.path().join("actions.json");
        std::fs::write(&actions, r#"{"actions":[]}"#).expect("actions file");

        let error = plan_app_inspection(
            &destination,
            InspectRequest {
                output: PathBuf::from("inspect.json"),
                viewport: None,
                actions: Some(actions),
                dump: None,
                targets: None,
                audit: false,
                audit_report: None,
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("must contain a JSON array"));
    }
}

#[test]
fn package_size_is_reported_against_the_app_budget() {
    assert_eq!(size::parse_size("4096").unwrap(), 4096);
    assert_eq!(size::parse_size("1.5 MiB").unwrap(), 1_572_864);
    assert_eq!(size::parse_size("900KB").unwrap(), 900_000);
    assert!(size::parse_size("2 GB").is_err());
    assert!(size::parse_size("MiB").is_err());

    assert_eq!(
        size::Budget::from_manifest("[package]\nid = \"x\"\n").unwrap(),
        size::Budget::default()
    );
    assert_eq!(
        size::Budget::from_manifest("[budget]\npackage = \"1 MiB\"\nbinary = 800000\n").unwrap(),
        size::Budget {
            package: Some(1024 * 1024),
            binary: Some(800_000)
        }
    );
    let misspelt = size::Budget::from_manifest("[budget]\npackages = \"1 MiB\"\n").unwrap_err();
    assert!(format!("{misspelt:#}").contains("unknown budget key"));

    let own = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    if cfg!(all(
        target_os = "linux",
        target_pointer_width = "64",
        target_endian = "little"
    )) {
        let sections = size::elf_sections(&own).expect("this test binary is ELF64");
        assert!(sections.code > 0 && sections.read_only > 0);
        assert!(
            sections.code + sections.read_only + sections.linking + sections.other
                <= own.len() as u64
        );
    }
    assert_eq!(size::elf_sections(b"not an executable"), None);
    assert_eq!(size::elf_sections(&own[..64.min(own.len())]), None);

    let temp = tempfile::tempdir().unwrap();
    let payload = temp.path();
    std::fs::create_dir_all(payload.join("bin")).unwrap();
    std::fs::write(payload.join("bin/app"), vec![0; 3000]).unwrap();
    std::fs::create_dir_all(payload.join("share")).unwrap();
    std::fs::write(payload.join("share/icon.svg"), vec![0; 100]).unwrap();
    let budget = size::Budget {
        package: Some(2000),
        binary: Some(2500),
    };
    let report = size::SizeReport::measure(
        payload,
        &[PathBuf::from("bin/app")],
        1500,
        budget,
        tilo_app_package::MAX_APP_TAPP_BYTES,
    )
    .unwrap();
    assert_eq!(
        report
            .files
            .iter()
            .map(|file| (file.path.clone(), file.bytes, file.entrypoint))
            .collect::<Vec<_>>(),
        [
            (PathBuf::from("bin/app"), 3000, true),
            (PathBuf::from("share/icon.svg"), 100, false)
        ]
    );
    assert_eq!(
        report.overruns(),
        ["bin/app is 500 B over the binary budget of 2.4 KiB"]
    );
    let rendered = report.render();
    assert!(
        rendered.contains("75% of the 2.0 KiB budget, 0% of the 8.0 MiB limit"),
        "{rendered}"
    );
    let json = report.to_json();
    assert_eq!(json["package_bytes"], 1500);
    assert_eq!(json["over_budget"].as_array().unwrap().len(), 1);

    let over = size::SizeReport::measure(
        payload,
        &[],
        2001,
        budget,
        tilo_app_package::MAX_APP_TAPP_BYTES,
    )
    .unwrap();
    assert_eq!(
        over.overruns(),
        ["the package is 1 B over its budget of 2.0 KiB"]
    );

    // A build that links the toolkit in answers to the registry's limit for
    // its platform, the one the registry enforces.
    let android = size::SizeReport::measure(
        payload,
        &[],
        16 * 1024 * 1024,
        size::Budget::default(),
        tilo_app_package::platform_size_limit(PackagePlatform::Android.registry_name()),
    )
    .unwrap();
    assert_eq!(android.limit, tilo_app_package::MAX_DESKTOP_APP_TAPP_BYTES);
    assert!(
        android.render().contains("25% of the 64.0 MiB limit"),
        "{}",
        android.render()
    );
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one scenario test: each phase is a former standalone test kept verbatim as a scoped block"
)]
fn packaging_is_scoped_safe_and_never_clobbers_output() {
    let starter = Scaffold::new();
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        starter.copy_to(&destination);

        let spec = load_app_package_spec(destination.clone()).expect("package spec");
        assert_eq!(spec.app_dir, destination);
        assert_eq!(spec.cargo_package, "reading-list");
        assert_eq!(
            spec.entrypoints,
            [("reading-list".into(), PathBuf::from("bin/reading-list"))]
        );
    }

    {
        let manifest = PathBuf::from("/workspace/demo/Cargo.toml");
        let executable = PathBuf::from("/workspace/target/release/demo");
        let line = serde_json::json!({
            "reason": "compiler-artifact",
            "manifest_path": manifest,
            "target": {"name": "demo", "kind": ["bin"]},
            "executable": executable,
        })
        .to_string();
        let mut artifacts = HashMap::new();
        collect_cargo_message(&line, &manifest, &mut artifacts);
        assert_eq!(artifacts.get("demo"), Some(&executable));

        let dependency = serde_json::json!({
            "reason": "compiler-artifact",
            "manifest_path": "/workspace/dependency/Cargo.toml",
            "target": {"name": "other", "kind": ["bin"]},
            "executable": "/workspace/target/release/other",
        })
        .to_string();
        collect_cargo_message(&dependency, &manifest, &mut artifacts);
        assert!(!artifacts.contains_key("other"));

        // Cargo spells the manifest as it was reached, here through a symlinked directory
        // (macOS's /tmp); the caller's canonical path names the same file.
        #[cfg(unix)]
        {
            let temp = tempfile::tempdir().expect("temp dir");
            let real = temp.path().join("real");
            std::fs::create_dir(&real).expect("real directory");
            std::fs::write(real.join("Cargo.toml"), "").expect("manifest");
            std::os::unix::fs::symlink(&real, temp.path().join("link")).expect("symlink");
            let canonical = real
                .join("Cargo.toml")
                .canonicalize()
                .expect("canonical manifest");
            let line = serde_json::json!({
                "reason": "compiler-artifact",
                "manifest_path": temp.path().join("link/Cargo.toml"),
                "target": {"name": "linked", "kind": ["bin"]},
                "executable": "/workspace/target/release/linked",
            })
            .to_string();
            collect_cargo_message(&line, &canonical, &mut artifacts);
            assert!(artifacts.contains_key("linked"));
        }
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        starter.copy_to(&destination);
        std::fs::create_dir(destination.join("dist")).expect("dist directory");
        std::fs::write(destination.join("dist/reading-list.tapp"), "existing")
            .expect("existing package");

        let error = package_app(
            &destination.join("src/lib.rs"),
            &PackageRequest {
                output: None,
                identity: None,
                profile: None,
                static_link: false,
                target: None,
                platform: PackagePlatform::Tilo,
                arch: None,
                features: Vec::new(),
                no_default_features: false,
                force: false,
                carried_apps: None,
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("pass --force"));
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        starter.copy_to(&destination);
        let cargo = destination.join("Cargo.toml");
        let source = std::fs::read_to_string(&cargo).expect("Cargo.toml");
        let without = source.replace("thin = [\"dep:runtime-dylib\"]\n", "");
        assert_ne!(source, without, "the scaffold declares a thin feature");
        std::fs::write(&cargo, without).expect("drop thin feature");
        assert!(
            !load_app_package_spec(destination.clone())
                .expect("spec")
                .thin_feature
        );
        let error = package_app(
            &destination,
            &PackageRequest {
                output: None,
                identity: None,
                profile: None,
                static_link: false,
                target: None,
                platform: PackagePlatform::Tilo,
                arch: None,
                features: Vec::new(),
                no_default_features: false,
                force: false,
                carried_apps: None,
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("--static"), "{error:#}");
    }

    {
        // An app on the published SDK has neither the feature nor the toolkit it names, which is
        // built from a Tilo tree: its build for Tilo OS links statically, as `tilolang new` says.
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        starter.copy_to(&destination);
        let cargo = destination.join("Cargo.toml");
        let source = std::fs::read_to_string(&cargo).expect("Cargo.toml");
        let published: String = source
            .replace("thin = [\"dep:runtime-dylib\"]\n", "")
            .lines()
            .filter(|line| !line.starts_with("runtime-dylib"))
            .fold(String::new(), |mut text, line| {
                text.push_str(line);
                text.push('\n');
                text
            });
        std::fs::write(&cargo, published).expect("published-SDK manifest");
        let target = NativeTarget::resolve(
            &destination,
            &PackageRequest {
                output: None,
                identity: None,
                profile: None,
                static_link: false,
                target: None,
                platform: PackagePlatform::Tilo,
                arch: None,
                features: Vec::new(),
                no_default_features: false,
                force: false,
                carried_apps: None,
            },
        )
        .expect("a published-SDK app builds for Tilo OS");
        assert!(!target.thin);
        assert_eq!(target.profile, "release");
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("reading-list");
        starter.copy_to(&destination);
        let spec = load_app_package_spec(destination).expect("spec");
        assert!(spec.thin_feature);
        let payload = temp.path().join("payload");
        std::fs::create_dir_all(payload.join("bin")).expect("payload");
        std::fs::write(payload.join("bin/reading-list"), b"\x7fELF not really").expect("binary");
        let identity_path = temp.path().join("publisher.json");
        std::fs::write(
            &identity_path,
            serde_json::json!({"secret_key_hex": "07".repeat(32)}).to_string(),
        )
        .expect("identity");
        let identity = pack::load_identity(&identity_path).expect("load identity");
        let output = temp.path().join("reading-list.tapp");
        let kinds = resource_kinds::declared_in(&spec.app_dir).expect("resource kinds");
        assert_eq!(
            kinds,
            ["local.dev.reading.list.greeting"],
            "the starter's resource, under the app's id"
        );
        let manifest = || {
            tilo_app_package::Manifest::from_toml_str(
                &std::fs::read_to_string(&spec.manifest_path).expect("manifest"),
            )
            .expect("parse manifest")
        };
        let packed =
            pack::pack_manifest(manifest(), kinds, &payload, &output, &identity).expect("pack");
        assert_eq!(
            packed.bytes,
            std::fs::metadata(&output).expect("tapp").len()
        );
        let reader = std::io::BufReader::new(std::fs::File::open(&output).expect("open"));
        let tapp = tilo_app_package::tapp::read(reader, &mut tilo_app_package::DiscardBlobs)
            .expect("decode");
        assert_eq!(tapp.meta.id.to_string(), packed.id);
        assert_eq!(
            tapp.meta.manifest.resources.kinds,
            ["local.dev.reading.list.greeting"],
            "the signed manifest declares the app's resource kinds"
        );
        assert_eq!(tapp.meta.publisher(), identity.public_key_bytes());
        assert!(tapp.missing().is_empty(), "the package carries its payload");

        let again = pack::pack_manifest(manifest(), Vec::new(), &payload, &output, &identity)
            .err()
            .expect("an existing output is not overwritten");
        assert!(format!("{again:#}").contains("creating"), "{again:#}");

        // The bytes written by pack_manifest match the canonical archive encoding.
        let mut expected_manifest = manifest();
        expected_manifest.publisher.identity =
            format!("ed25519:{}", hex::encode(identity.public_key_bytes()));
        expected_manifest.resources.kinds = vec!["local.dev.reading.list.greeting".into()];
        let repacked = tilo_app_package::pack(&payload, &expected_manifest, &identity).unwrap();
        assert_eq!(
            std::fs::read(&output).unwrap(),
            tilo_app_package::tapp::to_bytes(&repacked.meta, Some(&repacked)).unwrap()
        );

        // An oversized payload is refused and leaves nothing behind.
        let big_payload = temp.path().join("big-payload");
        std::fs::create_dir_all(big_payload.join("bin")).unwrap();
        std::fs::write(
            big_payload.join("bin/reading-list"),
            vec![0x5a; usize::try_from(tilo_app_package::MAX_APP_TAPP_BYTES).unwrap()],
        )
        .unwrap();
        let big_out_dir = temp.path().join("big-out");
        std::fs::create_dir(&big_out_dir).unwrap();
        let big_output = big_out_dir.join("reading-list.tapp");
        let oversized =
            pack::pack_manifest(manifest(), Vec::new(), &big_payload, &big_output, &identity)
                .err()
                .expect("oversized app must be refused");
        assert!(
            format!("{oversized:#}").contains("application tapp is"),
            "{oversized:#}"
        );
        assert!(
            std::fs::read_dir(&big_out_dir).unwrap().next().is_none(),
            "oversized pack_manifest must leave nothing behind"
        );
    }

    {
        let temp = tempfile::tempdir().expect("temp dir");
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        std::fs::create_dir_all(source.join("share/demo")).expect("source tree");
        std::fs::create_dir(&destination).expect("destination");
        std::fs::write(source.join("share/demo/message.txt"), "hello").expect("asset");
        copy_payload_tree(&source, &destination).expect("copy overlay");
        assert_eq!(
            std::fs::read_to_string(destination.join("share/demo/message.txt")).expect("copy"),
            "hello"
        );

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("share/demo/message.txt", source.join("link"))
                .expect("symlink");
            let error = copy_payload_tree(&source, &destination).unwrap_err();
            assert!(error.to_string().contains("unsupported symlink"));
        }
    }

    {
        assert!(validate_profile_name("release").is_ok());
        assert!(validate_profile_name("distribution-fast_2").is_ok());
        for invalid in ["", "../release", "release build", "debug;echo"] {
            assert!(
                validate_profile_name(invalid).is_err(),
                "accepted {invalid:?}"
            );
        }
    }
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one scenario test: each phase is a former standalone test kept verbatim as a scoped block"
)]
fn the_dev_loop_watches_rebuilds_and_restarts_only_on_real_edits() {
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let destination = temp.path().join("watchable");
        write_fixture_app(&destination);

        let roots = dev_watch_roots(&destination, true).expect("app and UI watch roots");
        let toolkit = |crate_dir: &str| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../crates")
                .join(crate_dir)
                .canonicalize()
                .unwrap()
        };
        assert_eq!(
            roots,
            [
                destination.canonicalize().unwrap(),
                toolkit("sdk/tilo-app"),
                // The widgets, the base under them and the runner that draws them: an edit to
                // any of the three is a change to the app's UI.
                toolkit("ui/ui-core"),
                toolkit("ui/ui-base"),
                toolkit("ui/ui-app"),
            ]
        );

        let app_only = dev_watch_roots(&destination, false).expect("app-only roots");
        assert_eq!(app_only, roots[..1]);

        std::fs::create_dir_all(destination.join("assets/icons")).expect("asset directories");
        std::fs::create_dir_all(destination.join("target/debug/deps")).expect("target directories");
        std::fs::create_dir_all(destination.join(".git/hooks")).expect("Git directories");
        let watched = source_watch_directories(&destination).expect("source watch directories");
        assert!(watched.contains(&destination));
        assert!(watched.contains(&destination.join("src")));
        assert!(watched.contains(&destination.join("assets/icons")));
        assert!(
            !watched
                .iter()
                .any(|path| path.starts_with(destination.join("target")))
        );
        assert!(
            !watched
                .iter()
                .any(|path| path.starts_with(destination.join(".git")))
        );
    }

    {
        let root = PathBuf::from("/workspace/apps/demo");
        let roots = [root.clone()];
        let changed = |path: &str| Event {
            path: root.join(path),
            kind: tilo_files::ChangeKind::Changed,
        };

        assert!(event_requires_restart(&changed("src/main.rs"), &roots));
        assert!(event_requires_restart(&changed("assets/icon.png"), &roots));
        assert!(event_requires_restart(
            &changed("assets/new-directory"),
            &roots
        ));
        assert!(
            !event_requires_restart(&changed("ui/main.json"), &roots),
            "serialized screens hot-reload without a process restart"
        );
        assert!(!event_requires_restart(
            &changed("target/debug/demo"),
            &roots
        ));
        assert!(!event_requires_restart(&changed("Cargo.lock"), &roots));
        assert!(!event_requires_restart(&changed("src/main.rs.swp"), &roots));
        assert!(!event_requires_restart(&changed(""), &roots));
        assert!(
            event_requires_restart(
                &Event {
                    path: root.clone(),
                    kind: tilo_files::ChangeKind::Rescan,
                },
                &roots
            ),
            "missed changes may have touched a source"
        );
    }

    {
        let root = PathBuf::from("/workspace/apps/demo");
        let roots = [root.clone()];
        let changed = |path: &str| Event {
            path: root.join(path),
            kind: tilo_files::ChangeKind::Changed,
        };
        let (sender, events) = mpsc::channel::<Event>();
        sender
            .send(changed("target/debug/demo"))
            .expect("queue build noise");
        sender
            .send(changed("src/app.rs"))
            .expect("queue newer source edit");
        drop(sender);
        assert!(drain_pending_restart_events(&events, &roots));
        assert!(events.try_recv().is_err(), "every queued event is drained");

        let (sender, events) = mpsc::channel::<Event>();
        sender
            .send(changed("Cargo.lock"))
            .expect("queue ignored lock update");
        drop(sender);
        assert!(!drain_pending_restart_events(&events, &roots));
    }

    #[cfg(unix)]
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let app = temp.path().join("app");
        std::fs::create_dir(&app).unwrap();
        let manifest = app.join("Cargo.toml");
        std::fs::write(
            &manifest,
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\ndefault-run = \"desktop\"\n",
        )
        .unwrap();
        let manifest = manifest.canonicalize().unwrap();
        let executable = app.join("target/debug/desktop");
        let message = serde_json::json!({
            "reason": "compiler-artifact",
            "manifest_path": manifest,
            "target": {"name": "desktop", "kind": ["bin"]},
            "executable": executable,
        });
        let cargo = app.join("fake-cargo");
        let argument_log = app.join("cargo-args.txt");
        std::fs::write(
            &cargo,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat <<'TILO_JSON'\n{message}\nTILO_JSON\n",
                argument_log.display()
            ),
        )
        .unwrap();
        seal_script(&cargo);
        let plan = CargoPlan {
            app_dir: app.clone(),
            program: cargo.into_os_string(),
            args: Vec::new(),
        };
        assert_eq!(build_dev_candidate(&plan).unwrap(), executable);
        assert_eq!(dev_binary_name(&manifest).unwrap(), "desktop");
        let arguments = std::fs::read_to_string(&argument_log).unwrap();
        assert!(arguments.contains("--bin\ndesktop\n"), "{arguments}");
        assert!(!arguments.contains("--profile"), "{arguments}");
        let DevCandidate::Built(optimised) =
            build_dev_candidate_interruptible(&plan, Some("thin-app"), None, &[]).unwrap()
        else {
            panic!("no watcher, so nothing supersedes the build");
        };
        assert_eq!(optimised, executable);
        let arguments = std::fs::read_to_string(&argument_log).unwrap();
        assert!(arguments.contains("--profile\nthin-app\n"), "{arguments}");

        let failing_cargo = app.join("failing-cargo");
        std::fs::write(&failing_cargo, "#!/bin/sh\nexit 9\n").unwrap();
        seal_script(&failing_cargo);
        let error = build_dev_candidate(&CargoPlan {
            app_dir: app,
            program: failing_cargo.into_os_string(),
            args: Vec::new(),
        })
        .unwrap_err();
        assert!(error.to_string().contains("exit status: 9"), "{error:#}");
    }

    #[cfg(unix)]
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let output = temp.path().join("invocation.txt");
        let executable = temp.path().join("app-bin");
        std::fs::write(
            &executable,
            format!(
                "#!/bin/sh\nprintf '%s\\n%s\\n%s\\n' \"$PWD\" \"$1\" \"$2\" > '{}'\n",
                output.display()
            ),
        )
        .unwrap();
        seal_script(&executable);
        let mut child = spawn_dev_binary(
            temp.path(),
            &executable,
            &[
                OsString::from("--document"),
                OsString::from("A file.tilo-doc"),
            ],
        )
        .unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(
            std::fs::read_to_string(output).unwrap(),
            format!("{}\n--document\nA file.tilo-doc\n", temp.path().display())
        );
    }
}

#[test]
#[cfg(unix)]
fn dev_build_cancels_when_a_newer_source_edit_arrives() {
    let temp = tempfile::tempdir().expect("temp dir");
    let app = temp.path().join("app");
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(
        app.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\ndefault-run = \"desktop\"\n",
    )
    .unwrap();
    let leader = app.join("leader.pid");
    let sleeper = app.join("sleeper.pid");
    let cargo = app.join("slow-cargo");
    std::fs::write(
        &cargo,
        format!(
            "#!/bin/sh\nset +m\nprintf '%s\\n' $$ > '{}'\nsleep infinity &\nprintf '%s\\n' $! > '{}'\nwait\n",
            leader.display(),
            sleeper.display()
        ),
    )
    .unwrap();
    seal_script(&cargo);
    let plan = CargoPlan {
        app_dir: app.clone(),
        program: cargo.into_os_string(),
        args: Vec::new(),
    };
    let roots = [app.clone()];
    let (sender, events) = mpsc::channel();
    let leader_watch = leader.clone();
    let sleeper_watch = sleeper.clone();
    let source = app.join("src/main.rs");
    let watcher = std::thread::spawn(move || {
        tilo_test_env::wait_until("the fake cargo and its child to start", || {
            leader_watch.is_file() && sleeper_watch.is_file()
        });
        let _ = sender.send(Event {
            path: source,
            kind: tilo_files::ChangeKind::Changed,
        });
    });
    // The fake build never ends on its own: only the cancel ends it.
    let (done, built) = mpsc::channel();
    std::thread::spawn(move || {
        let outcome = build_dev_candidate_interruptible(&plan, None, Some(&events), &roots)
            .map(|outcome| matches!(outcome, DevCandidate::Superseded))
            .map_err(|error| error.to_string());
        let _ = done.send(outcome);
    });
    let superseded = tilo_test_env::recv("the stale build to be cancelled", &built).unwrap();
    watcher.join().unwrap();
    assert!(superseded, "a source edit during the build must cancel it");
    let leader_pid = std::fs::read_to_string(&leader).unwrap_or_default();
    let sleeper_pid = std::fs::read_to_string(&sleeper).unwrap_or_default();
    assert!(
        !command_still_running(leader_pid.trim(), "sh"),
        "cargo process {leader_pid} still running"
    );
    assert!(
        !command_still_running(sleeper_pid.trim(), "sleep"),
        "rustc child {sleeper_pid} still running ({})",
        command_file_name(sleeper_pid.trim()).unwrap_or_else(|| "gone".into())
    );
}

#[test]
#[cfg(unix)]
fn dev_build_keeps_compiling_through_editor_noise() {
    let temp = tempfile::tempdir().expect("temp dir");
    let app = temp.path().join("app");
    std::fs::create_dir_all(app.join("target")).unwrap();
    let manifest = app.join("Cargo.toml");
    std::fs::write(
        &manifest,
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\ndefault-run = \"desktop\"\n",
    )
    .unwrap();
    let manifest = manifest.canonicalize().unwrap();
    let executable = app.join("target/debug/desktop");
    let message = serde_json::json!({
        "reason": "compiler-artifact",
        "manifest_path": manifest,
        "target": {"name": "desktop", "kind": ["bin"]},
        "executable": executable,
    });
    let cargo = app.join("noisy-cargo");
    std::fs::write(
        &cargo,
        format!("#!/bin/sh\nsleep 0.2\nprintf '%s\\n' '{message}'\n"),
    )
    .unwrap();
    seal_script(&cargo);
    let plan = CargoPlan {
        app_dir: app.clone(),
        program: cargo.into_os_string(),
        args: Vec::new(),
    };
    let roots = [app.clone()];
    let (sender, events) = mpsc::channel();
    sender
        .send(Event {
            path: app.join("target/debug/desktop"),
            kind: tilo_files::ChangeKind::Changed,
        })
        .unwrap();
    let outcome = build_dev_candidate_interruptible(&plan, None, Some(&events), &roots).unwrap();
    assert_eq!(outcome_path(outcome), executable);
}

/// True while `pid` is still the named command.
///
/// `kill -0` stays true for a zombie and for a pid the next test reused.
/// An empty `/proc/<pid>/cmdline` is a zombie or a recycled slot, not the
/// compiler this build started.
#[cfg(unix)]
fn command_still_running(pid: &str, name: &str) -> bool {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        if command_file_name(pid).as_deref() != Some(name) {
            return false;
        }
        if Instant::now() >= deadline {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn command_file_name(pid: &str) -> Option<String> {
    let pid = pid.parse::<i32>().ok()?;
    let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let first = bytes
        .split(|byte| *byte == 0)
        .next()
        .filter(|arg| !arg.is_empty())?;
    let name = first.rsplit(|byte| *byte == b'/').next().unwrap_or(first);
    Some(String::from_utf8_lossy(name).into_owned())
}

#[cfg(unix)]
fn outcome_path(outcome: DevCandidate) -> PathBuf {
    match outcome {
        DevCandidate::Built(path) => path,
        DevCandidate::Superseded => panic!("editor noise cancelled the build"),
    }
}

/// Wait for a file a spawned child writes. The deadline only bounds a child
/// that never writes it; a loaded runner can take seconds to start one.
#[cfg(unix)]
fn wait_for_file(path: &Path) {
    tilo_test_env::wait_until(path.display(), || path.is_file());
}

tilo_test_env::scenario! {
    fn doctor_reads_an_apps_framework_manifest_and_surface;

    phase doctor_recognises_the_framework_by_its_parsed_items;
    {
        let app = |files: &[(&str, &str)]| {
            let temp = tempfile::tempdir().expect("temp dir");
            std::fs::create_dir(temp.path().join("src")).expect("source directory");
            for (name, text) in files {
                std::fs::write(temp.path().join("src").join(name), text).expect("source file");
            }
            let mut checks = Vec::new();
            check_app_root(temp.path(), &mut checks);
            check_resource_action_surface(temp.path(), &mut checks);
            checks
                .into_iter()
                .map(|check| (check.status, check.detail))
                .collect::<Vec<_>>()
        };

        let qualified = app(&[
            ("lib.rs", "pub mod record;\npub mod resource;\n"),
            (
                "record.rs",
                "#[ui::tilo_resource::resource(kind = \"demo.thing\")]\nimpl Thing {}\n",
            ),
            (
                "resource.rs",
                "impl ui::framework::ResourceApp for App { type Resource = Thing; }\n",
            ),
        ]);
        assert_eq!(qualified[0].0, DoctorStatus::Pass, "{qualified:#?}");
        assert!(
            qualified[0]
                .1
                .contains("resource.rs implements ResourceApp"),
            "{qualified:#?}"
        );
        assert_eq!(qualified[1].0, DoctorStatus::Pass, "{qualified:#?}");

        let mentioned = app(&[(
            "lib.rs",
            "// #[resource(kind = \"x\")] and impl ResourceApp for App\n\
         const NOTE: &str = \"impl ResourceApp for App\";\n",
        )]);
        assert_eq!(mentioned[0].0, DoctorStatus::Warning, "{mentioned:#?}");
        assert_eq!(mentioned[1].0, DoctorStatus::Fail, "{mentioned:#?}");
    }

    phase doctor_reports_actionable_failures_in_app_manifests;
    {
        {
            let temp = tempfile::tempdir().expect("temp dir");
            std::fs::write(
                temp.path().join("Cargo.toml"),
                "[package]\nname = \"broken\"\nversion = \"0.1.0\"\n",
            )
            .expect("Cargo manifest");
            std::fs::write(temp.path().join("tilo-app.toml"), "not valid toml = [")
                .expect("Tilo manifest");

            let report = doctor_app(temp.path()).expect("doctor report");
            assert!(!report.is_ready());
            assert!(
                report
                    .checks
                    .iter()
                    .filter(|check| check.status == DoctorStatus::Fail)
                    .count()
                    >= 4,
                "{:#?}",
                report.checks
            );
            let summary = report.summary();
            assert!(summary.contains("missing dependency `ui`"));
            assert!(summary.contains("Not ready"));
        }

        {
            let temp = tempfile::tempdir().expect("temp dir");
            std::fs::create_dir(temp.path().join("src")).expect("source directory");
            std::fs::write(
                temp.path().join("src/lib.rs"),
                r#"
                    fn resources() {
                        let _ = ActionSpec::immediate("clear", "Clear", "doc.action", &());
                    }
                "#,
            )
            .expect("document-only resource source");
            let mut checks = Vec::new();
            check_resource_action_surface(temp.path(), &mut checks);
            assert_eq!(checks[0].status, DoctorStatus::Pass, "{checks:#?}");
        }

        {
            let temp = tempfile::tempdir().expect("temp dir");
            let app = temp.path().join("app");
            let sdk = temp.path().join("sdk");
            std::fs::create_dir_all(&app).expect("app directory");
            std::fs::create_dir_all(&sdk).expect("SDK directory");
            std::fs::write(
                sdk.join("Cargo.toml"),
                "[package]\nname = \"tilo-app\"\nversion = \"0.1.0\"\n",
            )
            .expect("SDK manifest");
            let manifest = r#"
                [package]
                name = "target-app"
                version = "0.1.0"

                [target.'cfg(unix)'.dependencies]
                ui = { package = "tilo-app", path = "../sdk" }
            "#
            .parse::<toml::Table>()
            .expect("target-specific manifest");
            let mut checks = Vec::new();
            check_ui_dependency(&app, &manifest, &mut checks);
            assert_eq!(checks[0].status, DoctorStatus::Pass, "{checks:#?}");
            assert!(checks[0].detail.contains("sdk"));
        }

        {
            let temp = tempfile::tempdir().expect("temp dir");
            let manifest = r#"
                [package]
                name = "target-app"
                version = "0.1.0"

                [target.'cfg(unix)'.dependencies]
                ui = { package = "not-tilo-app", path = "../sdk" }

                [target.'cfg(windows)'.dependencies]
                ui = { package = "tilo-app", version = "1" }
            "#
            .parse::<toml::Table>()
            .expect("target-specific manifest");
            let mut checks = Vec::new();
            check_ui_dependency(temp.path(), &manifest, &mut checks);
            assert_eq!(checks[0].status, DoctorStatus::Fail, "{checks:#?}");
            assert!(checks[0].detail.contains("not-tilo-app"));
        }
    }
}

#[test]
fn cargo_cache_paths_are_not_a_checkout_toolkit() {
    let home = Path::new("/home/ada/.cargo");
    assert!(standalone::in_cargo_cache(
        &home.join("git/checkouts/tilo-1a2b/0123456/crates/ui/ui-core")
    ));
    assert!(standalone::in_cargo_cache(
        &home.join("registry/src/index.crates.io-1a2b/tilolang-cli-0.1.0")
    ));
    assert!(!standalone::in_cargo_cache(Path::new(
        "/home/ada/src/tilo/crates/ui/ui-core"
    )));
}

#[test]
fn every_workspace_app_declares_what_it_uses_and_its_targets_provide_what_it_requires() {
    let apps = sources::workspace_apps(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    assert!(!apps.is_empty(), "the workspace ships no apps");
    let mut problems = Vec::new();
    for app in apps {
        let manifest = tilo_app_package::Manifest::from_toml_str(
            &std::fs::read_to_string(app.join("tilo-app.toml")).unwrap(),
        )
        .unwrap();
        let capabilities = &manifest.capabilities;
        let declared: Vec<&str> = capabilities
            .required
            .iter()
            .chain(&capabilities.optional)
            .map(String::as_str)
            .collect();
        for (capability, sites) in crate::capability_usage::undeclared(&app, &declared).unwrap() {
            problems.push(format!(
                "{}: uses {capability} ({:?})",
                app.display(),
                sites[0]
            ));
        }
        // A declared name no capability answers, whatever platforms the app
        // names: the per-target check below only sees the ones it does.
        for name in &declared {
            if tilo_caps::Capability::from_name(name).is_none() {
                problems.push(format!(
                    "{}: `{name}` is not a Tilo capability",
                    app.display()
                ));
            }
        }
        for platform in manifest.package.platforms() {
            let Some(target) = targets::Target::from_platform(platform.as_str()) else {
                continue;
            };
            for finding in tilo_caps::check(&capabilities.required, &capabilities.optional, target)
            {
                if finding.is_error(false) {
                    problems.push(format!("{} on {target}: {finding:?}", app.display()));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn a_capability_the_code_uses_must_be_declared_before_a_build() {
    let root = tempfile::tempdir().unwrap();
    let app = root.path().join("locator");
    write_fixture_app(&app);
    let mut lib = std::fs::read_to_string(app.join("src/lib.rs")).unwrap();
    lib.push_str("\npub fn locate() { let _ = ui::location::request_location(); }\n");
    std::fs::write(app.join("src/lib.rs"), lib).unwrap();
    let project = |app: &Path| targets::Project {
        app_dir: app.to_path_buf(),
        cargo_manifest: app.join("Cargo.toml"),
        package: "locator".into(),
        lib_name: "locator".into(),
        bin: "locator".into(),
        manifest_path: app.join("tilo-app.toml"),
        manifest: tilo_app_package::Manifest::from_toml_str(
            &std::fs::read_to_string(app.join("tilo-app.toml")).unwrap(),
        )
        .unwrap(),
        workspace_root: app.to_path_buf(),
        target_dir: app.join("target"),
        sdk_root: app.to_path_buf(),
    };
    let error = targets::check_target(&project(&app), targets::Target::Linux, false)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(
            "error[capability]: the code uses `location` but tilo-app.toml does not declare it"
        ),
        "{error}"
    );
    assert!(error.contains("--> src/lib.rs:"), "{error}");
    assert!(
        error.contains("tilolang add capability location"),
        "{error}"
    );

    let manifest = std::fs::read_to_string(app.join("tilo-app.toml")).unwrap();
    std::fs::write(
        app.join("tilo-app.toml"),
        manifest.replacen(
            "[publisher]",
            "[capabilities]\noptional = [\"location\"]\n\n[publisher]",
            1,
        ),
    )
    .unwrap();
    targets::check_target(&project(&app), targets::Target::Linux, false).unwrap();
}

/// One open window. Reload replaces `contents` and leaves `id` alone.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DevWindow {
    id: &'static str,
    contents: &'static str,
}

/// A reload builds new contents for each open window. It does not open,
/// close, or reorder them. One failure leaves every window untouched.
fn reload_open_windows(
    windows: &[DevWindow],
    mut updated: impl FnMut(&DevWindow) -> Result<&'static str, ()>,
) -> Result<Vec<DevWindow>, ()> {
    let mut next = Vec::with_capacity(windows.len());
    for window in windows {
        let contents = updated(window)?;
        next.push(DevWindow {
            id: window.id,
            contents,
        });
    }
    Ok(next)
}

/// Kills and reaps the stand-in app on every exit from the test, including a
/// failed assertion.
#[cfg(unix)]
struct KillOnDrop(std::process::Child);

#[cfg(unix)]
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

tilo_test_env::scenario! {
    #[cfg(unix)]
    fn the_dev_loop_starts_restarts_and_reloads_the_app;

    phase dev_restart_hands_the_checkpoint_to_the_next_process;
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let app = temp.path().join("app");
        std::fs::create_dir(&app).unwrap();
        let executable = app.join("demo");
        std::fs::write(
            &executable,
            "#!/bin/bash\n\
dir=\"$TILO_DEV_SESSION\"\n\
if [ -z \"$dir\" ]; then echo missing session >&2; exit 2; fi\n\
if [ -f \"$dir/checkpoint.bin\" ]; then\n\
  cp \"$dir/checkpoint.bin\" \"$dir/restored.part\"\n\
  mv \"$dir/restored.part\" \"$dir/restored\"\n\
fi\n\
trap 'printf document-route-caret > \"$dir/checkpoint.bin\"; exit 0' TERM\n\
touch \"$dir/ready\"\n\
while true; do\n\
  read -t 0.2 || true\n\
done\n",
        )
        .unwrap();
        seal_script(&executable);
        let session = dev_session_dir(&app);
        let _ = std::fs::remove_dir_all(&session);

        let mut child = Some(spawn_dev_binary(&app, &executable, &[]).unwrap());
        wait_for_file(&session.join("ready"));
        stop_dev_child(&mut child);
        let checkpoint = std::fs::read(session.join("checkpoint.bin")).unwrap_or_default();
        assert_eq!(checkpoint, b"document-route-caret");

        let mut next = Some(spawn_dev_binary(&app, &executable, &[]).unwrap());
        wait_for_file(&session.join("restored"));
        let restored = std::fs::read(session.join("restored")).unwrap_or_default();
        stop_dev_child(&mut next);
        let _ = std::fs::remove_dir_all(&session);
        assert_eq!(restored, b"document-route-caret");
    }

    phase rebuilt_dev_binary_receives_app_arguments_and_app_working_directory;
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let output = temp.path().join("invocation.txt");
        let executable = temp.path().join("app-bin");
        std::fs::write(
            &executable,
            format!(
                "#!/bin/sh\nprintf '%s\\n%s\\n%s\\n' \"$PWD\" \"$1\" \"$2\" > '{}'\n",
                output.display()
            ),
        )
        .unwrap();
        seal_script(&executable);
        let mut child = spawn_dev_binary(
            temp.path(),
            &executable,
            &[
                OsString::from("--document"),
                OsString::from("A file.tilo-doc"),
            ],
        )
        .unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(
            std::fs::read_to_string(output).unwrap(),
            format!(
                "{}\n--document\nA file.tilo-doc\n",
                temp.path().canonicalize().unwrap().display()
            )
        );
    }

    phase dev_reload_signal_updates_every_window_without_a_new_process;
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let state = temp.path().join("state");
        let script = temp.path().join("app");
        std::fs::write(
            &script,
            "#!/bin/bash\n\
state=\"$1\"\n\
printf '%s\\n' primary notes > \"$state.windows\"\n\
printf '%s\\n' 'primary=hello' 'notes=draft' > \"$state.contents\"\n\
printf '%s\\n' $$ > \"$state.pid\"\n\
trap 'printf \"%s\\n\" \"primary=hello-next\" \"notes=draft-next\" > \"$state.contents\"' USR1\n\
touch \"$state.ready\"\n\
while true; do sleep 0.2; done\n",
        )
        .unwrap();
        seal_script(&script);
        let child = KillOnDrop(
            std::process::Command::new(&script)
                .arg(&state)
                .spawn_locked()
                .expect("app process"),
        );
        let ready = state.with_extension("ready");
        tilo_test_env::wait_until("the app to open its windows", || ready.is_file());
        let pid = std::fs::read_to_string(state.with_extension("pid")).unwrap();
        assert!(
            reload_running_dev_app(&child.0),
            "the running app accepts an in-place reload"
        );
        let contents_path = state.with_extension("contents");
        let contents = tilo_test_env::wait_for("the app to reload its windows", || {
            let contents = std::fs::read_to_string(&contents_path).unwrap_or_default();
            contents.ends_with("notes=draft-next\n").then_some(contents)
        });
        drop(child);
        assert_eq!(
            std::fs::read_to_string(state.with_extension("windows")).unwrap(),
            "primary\nnotes\n"
        );
        assert_eq!(contents, "primary=hello-next\nnotes=draft-next\n");
        assert_eq!(
            std::fs::read_to_string(state.with_extension("pid")).unwrap(),
            pid,
            "reload stays in the process that owns the windows"
        );
    }
}

#[test]
#[cfg(unix)]
fn in_place_build_stages_a_library_the_open_process_can_load() {
    let temp = tempfile::tempdir().expect("temp dir");
    let app = temp.path().join("app");
    std::fs::create_dir_all(app.join("src")).unwrap();
    let manifest = app.join("Cargo.toml");
    std::fs::write(
        &manifest,
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[features]\nthin = [\"dep:runtime-dylib\"]\n",
    )
    .unwrap();
    std::fs::write(app.join("src/lib.rs"), "ui::dev_reload_entry!(App);\n").unwrap();
    let manifest = manifest.canonicalize().unwrap();
    let executable = app.join("target/debug/demo");
    let library = app.join("target/debug/libdemo.so");
    std::fs::create_dir_all(library.parent().unwrap()).unwrap();
    std::fs::write(&library, "library").unwrap();
    let log = app.join("cargo-args.txt");
    let cargo = app.join("fake-cargo");
    std::fs::write(
        &cargo,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\nargs=\"$*\"\ncase \"$args\" in\n*runtime-dylib*) exit 0 ;;\nesac\ncase \"$args\" in\n*cdylib*)\nprintf '%s\\n' '{{\"reason\":\"compiler-artifact\",\"manifest_path\":{},\"target\":{{\"name\":\"demo\"}},\"filenames\":[{}]}}'\nexit 0 ;;\nesac\nprintf '%s\\n' '{{\"reason\":\"compiler-artifact\",\"manifest_path\":{},\"target\":{{\"name\":\"demo\"}},\"executable\":{}}}'\n",
            log.display(),
            serde_json::to_string(&manifest).unwrap(),
            serde_json::to_string(&library).unwrap(),
            serde_json::to_string(&manifest).unwrap(),
            serde_json::to_string(&executable).unwrap(),
        ),
    )
    .unwrap();
    seal_script(&cargo);
    let plan = CargoPlan {
        app_dir: app.clone(),
        program: cargo.into_os_string(),
        args: Vec::new(),
    };
    let built = build_in_place_dev_app(&plan, None, &[], true).expect("in-place build");
    let DevCandidate::Built(host) = built else {
        panic!("the host should be built");
    };
    assert_eq!(host, executable);
    let staged = std::fs::read_to_string(dev_session_dir(&app).join("reload.path")).unwrap();
    let staged = PathBuf::from(staged.trim());
    assert_eq!(std::fs::read(&staged).unwrap(), b"library");
    // The fixture is outside the Tilo workspace: the toolkit is a dependency
    // of the host, not a package Cargo could select.
    let args = std::fs::read_to_string(&log).unwrap();
    assert!(!args.contains("runtime-dylib"), "{args}");
    assert!(args.contains("--target"), "{args}");
    assert!(args.contains("cdylib"), "{args}");
    assert!(args.contains("prefer-dynamic"), "{args}");
}

/// Make a test-written script executable without leaving a writable
/// descriptor on the executed inode: a sibling test thread that forks between
/// our write and its exec would otherwise make `execve` fail with ETXTBSY.
fn seal_script(path: &Path) {
    let draft = path.with_extension("draft");
    std::fs::rename(path, &draft).unwrap();
    let status = std::process::Command::new("install")
        .arg("-m")
        .arg("755")
        .arg(&draft)
        .arg(path)
        .status_locked()
        .unwrap();
    assert!(status.success(), "install {}", path.display());
    std::fs::remove_file(&draft).unwrap();
}

#[test]
fn ui_path_accepts_either_sdk_crate() {
    for crate_dir in ["ui/ui-core", "sdk/tilo-app"] {
        let ui = Path::new("../tilo/crates").join(crate_dir);
        assert_eq!(checkout_root_for_ui(&ui), Path::new("../tilo"));
    }
}

tilo_test_env::scenario! {
    fn in_place_reload_is_planned_staged_and_given_a_runtime_host;

    phase staging_a_reload_library_keeps_only_the_current_and_previous;
    {
        let app = tempfile::tempdir().unwrap();
        let session = dev_session_dir(app.path());
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(session.join("reload.seq"), "6").unwrap();
        for stale in ["reload-2.so", "reload-6.so"] {
            std::fs::write(session.join(stale), b"left by an earlier session").unwrap();
        }
        std::fs::write(session.join("notes.txt"), b"not a library").unwrap();
        let built = app.path().join("libapp.so");
        std::fs::write(&built, b"library").unwrap();
        let mut staged = Vec::new();
        for _ in 0..4 {
            staged.push(stage_dev_reload_library(app.path(), &built).unwrap());
        }
        let mut remaining = std::fs::read_dir(&session)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        remaining.sort();
        let result = std::fs::read_to_string(session.join("reload.path"));
        std::fs::remove_dir_all(&session).unwrap();
        assert_eq!(
            remaining,
            [
                "notes.txt",
                "reload-10.so",
                "reload-9.so",
                "reload.path",
                "reload.seq"
            ]
        );
        assert_eq!(result.unwrap().trim(), staged[3].display().to_string());
    }

    phase dev_session_dir_is_stable_and_outside_the_app_tree;
    {
        let app = PathBuf::from("/workspace/apps/demo");
        let session = dev_session_dir(&app);
        assert_eq!(session, dev_session_dir(&app));
        assert!(session.starts_with(std::env::temp_dir()));
        assert_ne!(session, app);
    }

    phase thin_dev_builds_link_the_toolkit_dynamically_inside_and_outside_the_workspace;
    {
        let manifest = Path::new("/apps/settings/Cargo.toml");
        let args = |step: &ThinDevStep| {
            step.cargo
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };

        let member = thin_dev_steps(
            manifest,
            "notes",
            &ThinDevLinkage::WorkspaceToolkit,
            None,
            true,
        );
        assert_eq!(
            member.iter().map(|step| step.label).collect::<Vec<_>>(),
            ["the reload host", "the reload library"]
        );
        assert!(
            member
                .iter()
                .all(|step| !args(step).contains(&"runtime-dylib".to_owned())),
            "a step that selects the toolkit with its own flags rebuilds it for every other step"
        );
        assert!(member.iter().all(|step| step.cargo.env.is_empty()));
        assert!(!args(&member[1]).contains(&"--target".to_owned()));

        let triple = "x86_64-unknown-linux-gnu";
        let standalone = thin_dev_steps(
            manifest,
            "notes",
            &ThinDevLinkage::Target(triple.into()),
            None,
            false,
        );
        assert_eq!(
            standalone.iter().map(|step| step.label).collect::<Vec<_>>(),
            ["the reload library"]
        );
        let library = args(&standalone[0]);
        let target = library.iter().position(|arg| arg == "--target").unwrap();
        assert_eq!(library[target + 1], triple);
        assert!(
            library
                .windows(2)
                .any(|pair| pair == ["--crate-type", "cdylib"])
        );
        let [(key, flags)] = standalone[0].cargo.env.as_slice() else {
            panic!("one rustflags variable: {:?}", standalone[0].cargo.env);
        };
        assert_eq!(key, "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS");
        assert!(flags.to_string_lossy().ends_with("-C prefer-dynamic"));

        assert!(
            member
                .iter()
                .all(|step| !args(step).contains(&"--profile".to_owned()))
        );
        let optimised = thin_dev_steps(
            manifest,
            "notes",
            &ThinDevLinkage::WorkspaceToolkit,
            Some(DEV_RELEASE_PROFILE),
            true,
        );
        assert!(optimised.iter().all(|step| {
            let args = args(step);
            let separator = args.iter().position(|arg| arg == "--").unwrap();
            args[..separator]
                .windows(2)
                .any(|pair| pair == ["--profile", "thin-app"])
        }));
        assert!(profile_reloads_in_place(None));
        assert!(profile_reloads_in_place(Some(DEV_RELEASE_PROFILE)));
        assert!(
            !profile_reloads_in_place(Some("release")),
            "an LTO profile cannot link the toolkit dynamically"
        );

        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        assert!(app_is_workspace_member(&repo.join("apps/imager")));
        let temp = tempfile::tempdir().unwrap();
        assert!(!app_is_workspace_member(temp.path()));
    }

    phase reload_replaces_the_contents_of_every_open_window;
    {
        let open = [
            DevWindow {
                id: "primary",
                contents: "hello",
            },
            DevWindow {
                id: "notes",
                contents: "draft",
            },
        ];
        let reloaded = reload_open_windows(&open, |window| {
            Ok(match window.id {
                "primary" => "hello-next",
                "notes" => "draft-next",
                _ => return Err(()),
            })
        })
        .expect("both windows reload");
        assert_eq!(
            reloaded.iter().map(|window| window.id).collect::<Vec<_>>(),
            vec!["primary", "notes"],
            "reload keeps each window and its order"
        );
        assert_eq!(reloaded[0].contents, "hello-next");
        assert_eq!(reloaded[1].contents, "draft-next");

        let failed = reload_open_windows(&open, |window| {
            if window.id == "notes" {
                Err(())
            } else {
                Ok("unused")
            }
        });
        assert!(failed.is_err(), "one failure reloads nothing");
        assert_eq!(open[0].contents, "hello");
        assert_eq!(open[1].contents, "draft");
    }

    phase in_place_reload_requires_the_shared_toolkit_and_the_entry_macro;
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let app = temp.path().join("app");
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::write(
            app.join("Cargo.toml"),
            "[features]\nthin = [\"dep:runtime-dylib\"]\n",
        )
        .unwrap();
        std::fs::write(app.join("src/lib.rs"), "ui::dev_reload_entry!(App);\n").unwrap();
        assert!(app_supports_in_place_reload(&app));
        std::fs::write(app.join("src/lib.rs"), "fn main() {}\n").unwrap();
        assert!(!app_supports_in_place_reload(&app));
    }

    phase the_dev_loop_supplies_a_runtime_host_only_where_none_serves;
    {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| OsString::from(value))
            }
        };
        assert!(wants_runtime_host(
            env(&[("XDG_CURRENT_DESKTOP", "GNOME")]),
            false
        ));
        assert!(
            !wants_runtime_host(env(&[]), true),
            "a workspace member builds its own"
        );
        assert!(!wants_runtime_host(
            env(&[("XDG_CURRENT_DESKTOP", "tilo")]),
            false
        ));
        assert!(!wants_runtime_host(
            env(&[("TILO_RUNTIME_BINARY", "/opt/host")]),
            false
        ));

        let checkout = tempfile::tempdir().expect("checkout");
        let tilo_app = checkout.path().join("crates/sdk/tilo-app/Cargo.toml");
        let runtime = checkout
            .path()
            .join("crates/core/tilo-runtime/Cargo.toml");
        for manifest in [&tilo_app, &runtime] {
            std::fs::create_dir_all(manifest.parent().expect("parent")).expect("crate dir");
            std::fs::write(manifest, "[package]\n").expect("manifest");
        }
        let metadata = serde_json::json!({"packages": [
            {"name": "tilo-ui", "manifest_path": "/elsewhere/crates/ui/ui-core/Cargo.toml"},
            {"name": "tilo-app", "manifest_path": tilo_app},
        ]});
        assert_eq!(
            sdk_root_from_metadata(&metadata).as_deref(),
            Some(checkout.path())
        );
        let without = serde_json::json!({"packages": [
            {"name": "tilo-app", "manifest_path": "/registry/tilo-app-0.1.0/Cargo.toml"},
        ]});
        assert_eq!(sdk_root_from_metadata(&without), None);
    }
}

tilo_test_env::scenario! {
    fn the_dev_loop_restarts_only_for_source_edits_it_watches;

    phase source_snapshot_sees_source_edits_and_leaves_build_output_out;
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::create_dir(root.join("target")).unwrap();
        std::fs::create_dir(root.join("ui")).unwrap();
        let source = root.join("src/lib.rs");
        std::fs::write(&source, "fn main() {}\n").unwrap();
        std::fs::write(root.join("target/stale.rs"), "fn ignored() {}\n").unwrap();
        std::fs::write(root.join("ui/screen.json"), "{}\n").unwrap();
        let roots = vec![root.to_path_buf()];
        let before = snapshot_restart_sources(&roots).expect("scan");
        assert!(before.contains_key(&source));
        assert!(!before.keys().any(|path| path.ends_with("stale.rs")));
        assert!(!before.keys().any(|path| path.ends_with("screen.json")));
        std::fs::write(&source, "fn main() { let _ = 1; }\n").unwrap();
        let after = snapshot_restart_sources(&roots).expect("rescan");
        assert_ne!(before, after);
    }

    phase source_snapshot_keeps_a_readable_root_when_another_cannot_be_read;
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let app = temp.path().join("app");
        std::fs::create_dir_all(app.join("src")).unwrap();
        let source = app.join("src/lib.rs");
        std::fs::write(&source, "fn main() {}\n").unwrap();
        let roots = vec![temp.path().join("missing"), app];
        let stamps = snapshot_restart_sources(&roots).expect("partial scan");
        assert!(stamps.contains_key(&source));
    }

    phase dev_watch_sees_saves_in_new_folders_and_leaves_build_output_out;
    {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path().join("app");
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        let roots = vec![root.clone()];
        let (sender, events) = mpsc::channel();
        let _watches = watch_dev_roots(&roots, move |event| {
            let _ = sender.send(event.clone());
        })
        .expect("watch");
        std::fs::write(root.join("target/debug/out"), b"built").unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        tilo_test_env::wait_until("the new folder to be reported", || {
            events
                .try_iter()
                .any(|event: Event| event.path == root.join("src"))
        });
        let source = root.join("src/lib.rs");
        std::fs::write(&source, "fn main() {}\n").unwrap();
        let mut seen = Vec::new();
        tilo_test_env::wait_until("the save to restart", || {
            seen.extend(events.try_iter());
            seen.iter()
                .any(|event| event.path == source && event_requires_restart(event, &roots))
        });
        assert!(
            seen.iter()
                .all(|event| !event.path.starts_with(root.join("target/debug"))),
            "nothing below target is reported: {seen:?}"
        );
    }

    phase build_tick_leaves_a_non_restart_flood_queued;
    {
        let root = PathBuf::from("/workspace/apps/demo");
        let roots = [root.clone()];
        let (sender, events) = mpsc::channel();
        let noise = Event {
            path: root.join("target/debug/demo"),
            kind: tilo_files::ChangeKind::Changed,
        };
        for _ in 0..=DEV_EVENT_DRAIN_LIMIT {
            sender.send(noise.clone()).expect("queue build noise");
        }
        assert!(!newer_source_during_build(&events, &roots));
        assert!(
            events.try_recv().is_ok(),
            "Cargo must be reaped before a flood of build output is drained"
        );
        drop(sender);
    }

    phase catalog_only_edits_reload_without_a_build;
    {
        let app = Path::new("/apps/demo");
        assert!(is_locale_catalog(
            app,
            Path::new("/apps/demo/locales/en-US.ftl")
        ));
        assert!(is_locale_catalog(
            app,
            Path::new("/apps/demo/locales/de-DE.FTL")
        ));
        assert!(!is_locale_catalog(
            app,
            Path::new("/apps/demo/locales/nested/en-US.ftl")
        ));
        assert!(!is_locale_catalog(
            app,
            Path::new("/apps/demo/src/locales.rs")
        ));
        assert!(!is_locale_catalog(
            app,
            Path::new("/apps/demo/locales/notes.txt")
        ));
        assert!(!is_locale_catalog(
            app,
            Path::new("/elsewhere/locales/en-US.ftl")
        ));

        let stamp = |secs| (SystemTime::UNIX_EPOCH + Duration::from_secs(secs), 10);
        let before = HashMap::from([
            (PathBuf::from("/apps/demo/locales/en-US.ftl"), stamp(1)),
            (PathBuf::from("/apps/demo/src/lib.rs"), stamp(1)),
            (PathBuf::from("/apps/demo/src/gone.rs"), stamp(1)),
        ]);
        let mut after = before.clone();
        assert!(changed_sources(&before, &after).is_empty());
        after.insert(PathBuf::from("/apps/demo/locales/en-US.ftl"), stamp(2));
        after.remove(Path::new("/apps/demo/src/gone.rs"));
        after.insert(PathBuf::from("/apps/demo/locales/fr-FR.ftl"), stamp(2));
        let mut changed = changed_sources(&before, &after);
        changed.sort();
        assert_eq!(
            changed,
            [
                Path::new("/apps/demo/locales/en-US.ftl"),
                Path::new("/apps/demo/locales/fr-FR.ftl"),
                Path::new("/apps/demo/src/gone.rs"),
            ]
        );
    }
}

#[test]
fn code_only_reads_past_quote_characters_and_raw_strings() {
    let source = concat!(
        "fn escape(t: &str) -> String { t.replace('\"', \"&quot;\").replace('\\'', \"'\") }\n",
        "const A: &str = r#\" d=\"1\" x=\"#;\n",
        "impl Resource for Artwork {}\n",
    );
    let code = rust_code_only(source);
    assert!(code.contains("impl Resource for Artwork"), "{code}");
    assert!(!code.contains("&quot;"), "{code}");
    assert_eq!(code.lines().count(), source.lines().count());
}

#[test]
fn validate_app_id_enforces_the_canonical_length_bound() {
    let at_limit = format!("org.example.{}", "a".repeat(243));
    assert_eq!(at_limit.len(), 255);
    assert!(
        validate_app_id(&at_limit).is_ok(),
        "three-part id of exactly 255 bytes must be accepted"
    );

    let too_long = format!("org.example.{}", "a".repeat(244));
    assert_eq!(too_long.len(), 256);
    let error = validate_app_id(&too_long)
        .expect_err("three-part id over 255 bytes must be refused")
        .to_string();
    assert!(
        error.contains("255"),
        "length refusal must name the 255-byte limit: {error}"
    );
}

/// The Tilo app is ready to build for Android as it is: Android loads its library, so it needs no
/// program of its own, and its window shows the shell's tilolang views, whose package publishes
/// the resources and actions they bind. A desktop build still asks for the program.
#[test]
fn the_tilo_app_is_ready_for_android_and_a_desktop_build_asks_for_its_program() {
    let phone = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../desktop/phone");
    let android = doctor_app_with_entry(phone.clone(), Entry::Library);
    assert!(android.is_ready(), "{}", android.summary());
    assert!(android.checks.iter().any(|check| {
        check.label == "resource/action surface"
            && check.status == DoctorStatus::Pass
            && check.detail.contains("tilolang views")
    }));

    let desktop = doctor_resolved_app(phone);
    assert!(
        desktop.checks.iter().any(|check| {
            check.label == "launch lifecycle" && check.status == DoctorStatus::Fail
        })
    );
}
