use std::path::Path;
use std::process::{Command, Output};
use tilo_test_env::SpawnUnderEnvLock as _;

use serde_json::Value;

fn tilo_app(dir: &Path, args: &[&str]) -> Output {
    Command::new(tilo_test_env::package_binary!("tilolang"))
        .args(args)
        .current_dir(dir)
        .env_remove("TILO_UI_PATH")
        .output_locked()
        .expect("run tilolang")
}

fn document(output: &Output) -> Value {
    let stdout = String::from_utf8(output.stdout.clone()).expect("UTF-8 stdout");
    assert_eq!(
        stdout.lines().count(),
        1,
        "stdout must be one JSON line, got {stdout:?}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_str(&stdout).expect("stdout is JSON")
}

tilo_test_env::scenario! {
    fn guides_are_served_offline_by_topic_and_alias;

    phase guides_work_offline_outside_an_app_and_emit_only_the_requested_task;
    {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            Command::new(tilo_test_env::package_binary!("tilolang"))
                .args(args)
                .current_dir(dir.path())
                .env("PATH", dir.path())
                .env("CARGO", dir.path().join("missing-cargo"))
                .env_remove("TILO_UI_PATH")
                .output_locked()
                .unwrap()
        };
        let index = run(&["guide", "--json"]);
        assert!(index.status.success(), "{index:?}");
        let index = document(&index);
        let topics = index["result"]["topics"].as_array().unwrap();
        assert_eq!(topics.len(), 7);
        for topic in topics {
            let id = topic["id"].as_str().unwrap();
            let human = run(&["guide", id]);
            assert!(human.status.success(), "{human:?}");
            let human = String::from_utf8(human.stdout).unwrap();
            let output = run(&["guide", id, "--json"]);
            assert!(output.status.success(), "{output:?}");
            assert!(
                output.stderr.is_empty(),
                "guide text is not duplicated to stderr"
            );
            let guide = document(&output);
            assert_eq!(guide["command"], "guide");
            assert_eq!(guide["result"]["topic"], id);
            assert_eq!(guide["result"]["format"], "markdown");
            assert_eq!(guide["result"]["content"], human);
            assert!(human.starts_with("# "));
            assert!(human.contains("tilolang "));
            assert!(human.len() < 3500, "one task should stay small: {id}");
        }
        for alias in ["undo", "history", "sync"] {
            let output = run(&["guide", alias, "--json"]);
            assert!(output.status.success(), "{alias}: {output:?}");
            assert!(output.stderr.is_empty());
            let guide = document(&output);
            assert_eq!(guide["result"]["topic"], "collaborate");
            assert_eq!(
                guide["result"]["source"],
                "docs/developers/tasks/collaborate.md"
            );
            let content = guide["result"]["content"].as_str().unwrap();
            assert!(content.contains("--from-example shared-checklist"));
            assert!(content.contains("undo_takes_back_only_my_own_actions"));
            assert!(content.contains("host integration tests"));
        }
        for alias in ["network", "http", "fetch", "metered", "offline"] {
            let output = run(&["guide", alias, "--json"]);
            assert!(output.status.success(), "{alias}: {output:?}");
            let guide = document(&output);
            assert_eq!(guide["result"]["topic"], "network");
            assert_eq!(
                guide["result"]["source"],
                "docs/developers/tasks/network.md"
            );
            let content = guide["result"]["content"].as_str().unwrap();
            assert!(content.contains("tilolang add capability network.http"));
            assert!(content.contains("error_for_status"));
            assert!(content.contains("permission grant"));
            assert!(content.contains("lossless hints"));
            assert!(content.contains("false answer stays unknown"));
        }
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
        let invalid = run(&["guide", "unknown", "--json"]);
        assert!(!invalid.status.success());
        let error = document(&invalid);
        assert_eq!(error["ok"], false);
        let message = error["usage"].as_str().unwrap();
        for topic in [
            "start",
            "actions",
            "collaborate",
            "permissions",
            "network",
            "verify",
            "publish",
        ] {
            assert!(
                message.contains(topic),
                "usage error suggests {topic}: {error}"
            );
        }
    }

    phase guides_permissions_aliases_are_offline_and_explain_live_refusal;
    {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            Command::new(tilo_test_env::package_binary!("tilolang"))
                .args(args)
                .current_dir(dir.path())
                .env("PATH", dir.path())
                .env("CARGO", dir.path().join("missing-cargo"))
                .env_remove("TILO_UI_PATH")
                .output_locked()
                .unwrap()
        };
        for alias in ["permissions", "roles", "access"] {
            let output = run(&["guide", alias, "--json"]);
            assert!(output.status.success(), "{alias}: {output:?}");
            assert!(output.stderr.is_empty());
            let guide = document(&output);
            assert_eq!(guide["result"]["topic"], "permissions");
            assert_eq!(
                guide["result"]["source"],
                "docs/developers/tasks/permissions.md"
            );
            let content = guide["result"]["content"].as_str().unwrap();
            assert!(content.contains("ActionKind::Outside"));
            assert!(content.contains("set_role"));
            assert!(content.contains("invoke"));
            assert!(content.contains("outside the replicated resource"));
            assert!(content.contains("host integration"));
        }
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
    }
}

#[test]
fn new_dry_run_lists_every_planned_file_in_both_modes() {
    let dir = tempfile::tempdir().unwrap();
    let human = tilo_app(dir.path(), &["new", "notes", "--rust", "--dry-run"]);
    assert!(human.status.success());
    let human = String::from_utf8(human.stdout).unwrap();
    for file in [
        "Cargo.toml",
        "src/lib.rs",
        "tilo-app.toml",
        "locales/en-US.ftl",
    ] {
        assert!(human.contains(&format!("\n  {file}")), "{human}");
    }

    let output = tilo_app(
        dir.path(),
        &["new", "notes", "--rust", "--dry-run", "--json"],
    );
    assert!(output.status.success());
    let report = document(&output);
    assert_eq!(report["ok"], true);
    assert_eq!(report["command"], "new");
    assert_eq!(report["result"]["dry_run"], true);
    let files = report["result"]["files"].as_array().unwrap();
    assert!(files.iter().any(|file| file == "Cargo.toml"), "{report}");
    assert!(
        Path::new(report["result"]["app_dir"].as_str().unwrap()).is_absolute(),
        "{report}"
    );
    assert!(
        !dir.path().join("notes").exists(),
        "a dry run writes nothing"
    );
}

tilo_test_env::scenario! {
    fn examples_are_listed_shown_and_emitted_from_the_embedded_set;

    phase focused_examples_show_one_example_offline_outside_a_checkout;
    {
        let dir = tempfile::tempdir().unwrap();
        let output = Command::new(tilo_test_env::package_binary!("tilolang"))
            .args(["examples", "shared-checklist", "--json"])
            .current_dir(dir.path())
            .env("PATH", dir.path())
            .env("CARGO", dir.path().join("missing-cargo"))
            .env_remove("TILO_UI_PATH")
            .output_locked()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(
            output.stderr.is_empty(),
            "metadata is not duplicated to stderr"
        );
        let result = document(&output);
        assert_eq!(result["command"], "examples");
        assert_eq!(result["result"]["example"]["name"], "shared-checklist");
        assert!(result["result"]["examples"].is_null());
        assert!(
            result["result"]["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|file| file == "app.tl")
        );
        assert_eq!(
            result["result"]["create_command"],
            "tilolang new NAME --from-example shared-checklist"
        );
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
    }

    phase focused_examples_emit_exact_embedded_sources_once_in_each_mode;
    {
        let dir = tempfile::tempdir().unwrap();
        let args = ["examples", "shared-checklist", "--file", "app.tl"];
        let human = tilo_app(dir.path(), &args);
        assert!(human.status.success(), "{human:?}");
        let expected = include_str!("../../../../examples/apps/shared-checklist/app.tl");
        assert_eq!(human.stdout, expected.as_bytes());
        let mut args = args.to_vec();
        args.push("--json");
        let output = tilo_app(dir.path(), &args);
        assert!(output.status.success(), "{output:?}");
        assert!(
            output.stderr.is_empty(),
            "source is not duplicated to stderr"
        );
        let result = document(&output);
        assert_eq!(result["result"]["file"], "app.tl");
        assert_eq!(result["result"]["content"], expected);
        assert_eq!(result["result"]["example"]["name"], "shared-checklist");
    }

    phase focused_examples_refuse_unknown_files_without_reading_the_filesystem;
    {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("outside.txt"), "outside example fixture").unwrap();
        for path in ["outside.txt", "../../Cargo.toml", "/etc/passwd"] {
            let output = tilo_app(
                dir.path(),
                &["examples", "shared-checklist", "--file", path, "--json"],
            );
            assert!(!output.status.success());
            let report = document(&output);
            assert_eq!(report["ok"], false);
            assert_eq!(report["command"], "examples");
            let error = report["error"].as_str().unwrap();
            assert!(error.contains("choose one of:"));
            assert!(error.contains("app.tl"));
            assert!(!String::from_utf8_lossy(&output.stdout).contains("outside example fixture"));
        }
        let missing_name = tilo_app(
            dir.path(),
            &["examples", "--file", "app.tl", "--json"],
        );
        assert!(!missing_name.status.success());
        assert_eq!(document(&missing_name)["ok"], false);
        let unknown = tilo_app(dir.path(), &["examples", "unknown", "--json"]);
        assert!(!unknown.status.success());
        assert!(
            document(&unknown)["error"]
                .as_str()
                .unwrap()
                .contains("shared-checklist")
        );
    }

    phase examples_are_listed_in_both_modes;
    {
        let dir = tempfile::tempdir().unwrap();
        let human = tilo_app(dir.path(), &["examples"]);
        assert!(human.status.success());
        let human = String::from_utf8(human.stdout).unwrap();
        assert!(human.contains("shared-checklist"), "{human}");
        assert!(human.contains("--from-example"), "{human}");

        let output = tilo_app(dir.path(), &["examples", "--json"]);
        assert!(output.status.success());
        assert!(
            output.stderr.is_empty(),
            "example list is not duplicated to stderr"
        );
        let report = document(&output);
        assert_eq!(report["ok"], true);
        let examples = report["result"]["examples"].as_array().unwrap();
        assert_eq!(examples[0]["name"], "counter");
        assert_eq!(examples[0]["path"], "examples/apps/counter");

        let refused = tilo_app(
            dir.path(),
            &[
                "new",
                "notes",
                "--from-example",
                "no-such-example",
                "--json",
            ],
        );
        assert!(!refused.status.success());
        let report = document(&refused);
        assert!(
            report["error"].as_str().unwrap().contains("counter"),
            "the error names the examples there are: {report}"
        );
    }
}

tilo_test_env::scenario! {
    fn json_mode_prints_one_document_whatever_the_command_does;

    phase github_ci_reports_both_workflows_without_extra_json_output;
    {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tilo-app.toml"), "").unwrap();
        let args = ["add", "ci", "--forge", "github", "--dry-run"];
        let human = tilo_app(dir.path(), &args);
        assert!(human.status.success(), "{human:?}");
        let text = String::from_utf8(human.stdout).unwrap();
        assert!(text.contains("tilo.yml"));
        assert!(text.contains("tilo-build.yml"));
        let mut args = args.to_vec();
        args.push("--json");
        let output = tilo_app(dir.path(), &args);
        assert!(output.status.success(), "{output:?}");
        let report = document(&output);
        assert_eq!(report["ok"], true);
        assert_eq!(report["result"]["written"], false);
        for field in ["path", "reusable_path"] {
            assert!(Path::new(report["result"][field].as_str().unwrap()).is_absolute());
        }
        assert!(!dir.path().join(".github").exists());
        let output = tilo_app(dir.path(), &["add", "ci", "--forge", "github", "--json"]);
        assert!(output.status.success(), "{output:?}");
        let report = document(&output);
        assert_eq!(report["result"]["written"], true);
        for field in ["path", "reusable_path"] {
            assert!(Path::new(report["result"][field].as_str().unwrap()).is_file());
        }
    }

    phase templates_are_listed_in_both_modes;
    {
        let dir = tempfile::tempdir().unwrap();
        let human = tilo_app(dir.path(), &["new", "--list-templates"]);
        assert!(human.status.success());
        let human = String::from_utf8(human.stdout).unwrap();
        assert!(human.contains("starter"), "{human}");
        assert!(human.contains("(default)"), "{human}");

        let output = tilo_app(dir.path(), &["new", "--list-templates", "--json"]);
        assert!(output.status.success());
        let report = document(&output);
        assert_eq!(report["ok"], true);
        let names: Vec<_> = report["result"]["templates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|template| template["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["starter", "document", "collection", "graph"]);
    }

    phase json_never_prompts_and_reports_failures_as_documents;
    {
        let dir = tempfile::tempdir().unwrap();
        let output = tilo_app(dir.path(), &["new", "--json"]);
        assert!(!output.status.success());
        let report = document(&output);
        assert_eq!(report["ok"], false);
        assert!(
            report["error"].as_str().unwrap().contains("name"),
            "{report}"
        );

        let output = tilo_app(dir.path(), &["--json", "no-such-command"]);
        assert_eq!(output.status.code(), Some(2));
        let report = document(&output);
        assert_eq!(report["ok"], false);
        assert!(
            report["usage"].as_str().unwrap().contains("Usage"),
            "{report}"
        );
    }

    phase child_process_output_moves_to_stderr;
    {
        let dir = tempfile::tempdir().unwrap();
        let graph = dir.path().join("main.json");
        let init = tilo_app(
            dir.path(),
            &["ui", "init", graph.to_str().unwrap(), "--json"],
        );
        assert_eq!(document(&init)["result"]["action"], "create");

        // Installed by a separate process: a sibling test thread forking while we
        // hold a writable descriptor on the script would make its exec ETXTBSY.
        let draft = dir.path().join("noisy-builder.draft");
        std::fs::write(&draft, "#!/bin/sh\necho builder-noise-on-stdout\n").unwrap();
        let builder = dir.path().join("noisy-builder");
        let installed = Command::new("install")
            .arg("-m")
            .arg("755")
            .arg(&draft)
            .arg(&builder)
            .status_locked()
            .unwrap();
        assert!(installed.success());
        let output = tilo_app(
            dir.path(),
            &[
                "ui",
                "edit",
                graph.to_str().unwrap(),
                "--builder",
                builder.to_str().unwrap(),
                "--json",
            ],
        );
        assert!(output.status.success(), "{output:?}");
        let report = document(&output);
        assert_eq!(report["result"]["action"], "edit");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("builder-noise-on-stdout"),
            "child output stays visible on stderr"
        );
    }

    phase a_failed_verdict_still_carries_its_report;
    {
        let dir = tempfile::tempdir().unwrap();
        let created = tilo_app(dir.path(), &["new", "notes", "--rust", "--json"]);
        assert_eq!(document(&created)["ok"], true);
        std::fs::remove_file(dir.path().join("notes/src/main.rs")).unwrap();

        let output = tilo_app(dir.path(), &["doctor", "notes", "--json"]);
        assert!(!output.status.success());
        let report = document(&output);
        assert_eq!(report["ok"], false);
        let checks = report["result"]["checks"]
            .as_array()
            .expect("doctor checks");
        assert!(
            checks.iter().any(|check| check["status"] == "fail"),
            "{report}"
        );
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_machine_without_fonts_checks_its_apps_in_tilos_catalog() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap();
    let app = dir.path().join("demo");
    let new = Command::new(tilo_test_env::package_binary!("tilolang"))
        .args([
            "new",
            "demo",
            "--id",
            "org.example.demo",
            "--rust",
            "--directory",
        ])
        .arg(&app)
        .arg("--ui-path")
        .arg(checkout.join("crates/ui/ui-core"))
        .current_dir(dir.path())
        .env_remove("TILO_UI_PATH")
        .output_locked()
        .unwrap();
    assert!(new.status.success(), "{new:?}");

    let marker = dir.path().join("cargo-invoked");
    let cargo = dir.path().join("cargo-guard");
    std::fs::write(&cargo, "#!/bin/sh\n: > \"$CARGO_GUARD_MARKER\"\nexit 91\n").unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = Command::new(checkout.join("tools/with-test-environment.sh"))
        .arg("env")
        .arg(format!("XDG_DATA_DIRS={}", dir.path().display()))
        .arg(format!("XDG_DATA_HOME={}", dir.path().display()))
        .arg(tilo_test_env::package_binary!("tilolang"))
        .args(["check", "--json"])
        .arg(&app)
        .env("CARGO", &cargo)
        .env("CARGO_GUARD_MARKER", &marker)
        .output_locked()
        .unwrap();
    // No font in any directory the machine's fonts live in: the app's tests set text in Tilo's
    // catalog, so the fonts stage passes and the check goes on to Cargo, which the guard stops.
    assert!(!output.status.success(), "{output:?}");
    let report = document(&output);
    let progress = String::from_utf8_lossy(&output.stderr);
    assert!(
        progress.contains("Tilo's fonts: "),
        "the fonts stage named no catalog: {progress}"
    );
    assert!(
        report["error"]
            .as_str()
            .is_some_and(|error| error.starts_with("Rust formatting failed")),
        "{report}"
    );
    assert!(
        marker.exists(),
        "the check stopped before Cargo on a machine without fonts: {report}"
    );

    // Without Rust either, the check says to install it rather than that a program is missing.
    let output = Command::new(checkout.join("tools/with-test-environment.sh"))
        .arg("env")
        .arg(format!("XDG_DATA_DIRS={}", dir.path().display()))
        .arg(format!("XDG_DATA_HOME={}", dir.path().display()))
        .arg(tilo_test_env::package_binary!("tilolang"))
        .args(["check", "--json"])
        .arg(&app)
        .env("CARGO", dir.path().join("no-rust/cargo"))
        .output_locked()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let report = document(&output);
    let error = report["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("Rust isn't installed") && error.contains("https://rustup.rs"),
        "{report}"
    );
}
