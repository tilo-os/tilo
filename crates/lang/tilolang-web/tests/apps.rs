//! The repository's tilolang apps as a page runs them: their files handed over as text, compiled,
//! run over their first scenario and written as HTML, then acted on as a person acts on the page.
#![allow(
    clippy::expect_used,
    reason = "a failed expectation in a test is its assertion"
)]

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value as Json;

/// Every file below `apps/tl`, by its path from the repository's root, as a page holds them: the
/// files a package ships under `media/` as base64, since a page's answer is JSON text; and the
/// manifest and surface of every native app in `apps/` that has both, which `build-page.sh`
/// hands over too and a package may `use` as metadata.
/// Whether the page's map (`build-page.sh`) carries the file: a package's sources, catalogues and
/// ids lock, and a native app's manifest and compiled surface. The test hands the page what the
/// page is handed, so a file the page leaves out is missing here too.
fn page_carries(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("tl" | "ftl")
    ) || matches!(name, "app.ids" | "tilo-app.toml" | "surface.json")
}

fn app_files() -> BTreeMap<String, String> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut out = BTreeMap::new();
    let mut dirs = vec![repo.join("apps/tl")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("apps/tl reads") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let shown = path.strip_prefix(&repo).expect("below the repo");
            let shown = shown.display().to_string();
            let shipped = path
                .components()
                .any(|component| component.as_os_str() == "media");
            if shipped {
                use base64::Engine as _;
                let bytes = std::fs::read(&path).expect("a shipped file reads");
                out.insert(
                    shown,
                    base64::engine::general_purpose::STANDARD.encode(bytes),
                );
            } else if page_carries(&path)
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                out.insert(shown, text);
            }
        }
    }
    for entry in std::fs::read_dir(repo.join("apps")).expect("apps reads") {
        let app = entry.expect("an entry").path();
        if !(app.join("tilo-app.toml").is_file() && app.join("surface.json").is_file()) {
            continue;
        }
        for name in ["tilo-app.toml", "surface.json"] {
            let shown = app
                .join(name)
                .strip_prefix(&repo)
                .expect("below the repo")
                .display()
                .to_string();
            out.insert(
                shown,
                std::fs::read_to_string(app.join(name)).expect("reads"),
            );
        }
    }
    out
}

fn files_json(files: &BTreeMap<String, String>) -> String {
    serde_json::to_string(files).expect("files serialize")
}

fn open(files: &str, root: &str, options: &str) -> Json {
    serde_json::from_str(&tilolang_web::open_app(files, root, options)).expect("JSON answer")
}

fn act(handle: u32, id: u32, target: Option<&str>, action: &str) -> Json {
    serde_json::from_str(&tilolang_web::app_act(
        handle,
        id,
        target.map(str::to_owned),
        action,
    ))
    .expect("JSON answer")
}

/// The `data-p` and `data-t` of the first element whose `data-a` is `action` and whose tag, or
/// what follows it, holds `near`.
fn element(body: &str, action: &str, near: &str) -> Option<(u32, Option<String>)> {
    let marker = format!("data-a=\"{action}\"");
    body.split('<').find_map(|tag| {
        let (tag, after) = tag.split_once('>')?;
        if !tag.contains(&marker) || !(tag.contains(near) || after.contains(near)) {
            return None;
        }
        let attr = |name: &str| {
            let (_, from) = tag.split_once(&format!("{name}=\""))?;
            from.split_once('"').map(|(value, _)| value.to_owned())
        };
        Some((attr("data-p")?.parse().ok()?, attr("data-t")))
    })
}

fn handle(answer: &Json) -> u32 {
    answer["handle"]
        .as_u64()
        .and_then(|handle| u32::try_from(handle).ok())
        .expect("a handle")
}

#[test]
fn every_app_opens_over_its_first_scenario_as_a_page() {
    let files = files_json(&app_files());
    // What each app's first scenario puts in front of the person.
    let apps = [
        ("apps/tl/counter", None),
        ("apps/tl/board", None),
        ("apps/tl/discussion", None),
        ("apps/tl/tasks", Some("Buy oat milk")),
        ("apps/tl/notes", None),
        ("apps/tl/chat", None),
        ("apps/tl/mail", None),
        ("apps/tl/tube", None),
        ("apps/tl/music", Some("First Light")),
        ("apps/tl/today", None),
        ("apps/tl/views", None),
        ("apps/tl/gallery", None),
        // Apps that `use` another package of `apps/tl` described by its compiled surface.
        ("apps/tl/totp", None),
        ("apps/tl/migrate", None),
        ("apps/tl/settings", None),
        // Apps with no root, drawn over the session's resource as the session draws them.
        ("apps/tl/osk", Some("Space")),
        ("apps/tl/onboarding", Some("Step 1 of 4")),
        ("apps/tl/terminal", None),
    ];
    let mut failures = Vec::new();
    for (root, shows) in apps {
        let answer = open(&files, root, "");
        if answer["ok"] != true {
            failures.push(format!("{root}: {}", answer["message"]));
            continue;
        }
        let body = answer["body"].as_str().expect("a body");
        let scenario = &answer["scenario"];
        eprintln!(
            "{root}: scenario {scenario}, {} bytes of HTML, {} actionable elements",
            body.len(),
            body.matches("data-a=").count()
        );
        if let Some(shows) = shows
            && !body.contains(shows)
        {
            failures.push(format!("{root}: the page does not show {shows:?}"));
        }
        eprintln!("{root} gaps: {}", answer["gaps"]);
        if page_text(body).trim().is_empty() {
            failures.push(format!("{root}: the page shows no words"));
        }
        assert!(tilolang_web::app_close(handle(&answer)));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_song_playing_plays_the_tone_the_package_ships() {
    let files = app_files();
    assert!(
        files.contains_key("apps/tl/music/media/first-light.wav"),
        "the scenario's tone is the package's own file"
    );
    assert!(
        !files.values().any(|text| text.contains("music.example")),
        "nothing the page is handed names a domain that cannot answer"
    );
    let answer = open(&files_json(&files), "apps/tl/music", "");
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    assert_eq!(answer["scenario"], "a song playing");
    let body = answer["body"].as_str().expect("a body");
    assert!(body.contains("First Light"), "{body}");
    assert!(!body.contains("music.example"), "no fetch to a dead domain");
    // The page installed the file the scenario names, and the address the view declares plays
    // its bytes: a page's media element gets a blob URL of them, never a URL to fetch.
    let played =
        tilolang_window::media_source::playable("pkg:media/first-light.wav", Some("First Light"));
    assert_ne!(played, "pkg:media/first-light.wav");
    assert!(!played.contains("music.example"), "{played}");
    #[cfg(not(target_arch = "wasm32"))]
    {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../apps/tl/music/media/first-light.wav");
        let bytes = std::fs::read(played.strip_prefix("file://").expect("a staged file"))
            .expect("the staged tone reads");
        assert_eq!(
            bytes,
            std::fs::read(shipped).expect("the shipped tone reads")
        );
    }
    tilolang_web::app_close(handle(&answer));
}

#[test]
fn a_task_ticked_on_the_page_is_done_in_the_next_patch() {
    let files = files_json(&app_files());
    let answer = open(&files, "apps/tl/tasks", r#"{"scenario": "a busy week"}"#);
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    let handle = handle(&answer);
    let body = answer["body"].as_str().expect("a body");
    let (id, target) = element(body, "toggle", "Sort the paper mail")
        .or_else(|| element(body, "toggle", ""))
        .expect("a task to tick");
    let acted = act(handle, id, target.as_deref(), "\"toggle\"");
    assert_eq!(acted["ok"], true, "{}", acted["message"]);
    let patches = acted["patches"].as_array().expect("patches");
    assert!(!patches.is_empty(), "ticking a task changes the page");
    tilolang_web::app_close(handle);
}

#[test]
fn a_pages_copy_link_names_the_resource_again_under_the_workspaces_page() {
    const SITE: &str = "https://tilo.so/";
    const ORIGIN: &str = "https://ada.tilo.cloud";
    const WORKSPACE: &str = "6f1c2b9e-0d4a-4c1e-9b7a-2f3d1e5c8a90";
    const ROOT: &str = "tl:so.tilo.notes:root-v7cub7aw";
    let files = files_json(&app_files());
    let options = serde_json::json!({
        "linkHome": {
            "origin": ORIGIN,
            "workspace": WORKSPACE,
            "web_entry": SITE,
        }
    })
    .to_string();
    let answer = open(&files, "apps/tl/notes", &options);
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    let page = handle(&answer);
    let answer: Json =
        serde_json::from_str(&tilolang_web::app_share(page, ROOT)).expect("JSON answer");
    assert_eq!(answer["ok"], true, "{answer}");
    let url = answer["url"].as_str().expect("a link");
    // The link names the workspace's page, the notebook's app, its record and the resource
    // again, as a browser opens one.
    assert!(
        url.starts_with("https://tilo.so/app/#/@ada.tilo.cloud/w/"),
        "the workspace's page, one app full tab, the host it opens on: {url}"
    );
    assert!(url.contains(WORKSPACE), "the workspace it names: {url}");
    assert!(
        url.contains("/so.tilo.notes/-/tl.so.tilo.notes.Notebook/tl:so.tilo.notes:root-v7cub7aw"),
        "the notebook it names: {url}"
    );
    // A page no workspace stands behind has no page to mint a link under: the same system words
    // a native window hears.
    let answer = open(&files, "apps/tl/notes", "");
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    let plain = handle(&answer);
    let answer: Json =
        serde_json::from_str(&tilolang_web::app_share(plain, ROOT)).expect("JSON answer");
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["message"]
            .as_str()
            .is_some_and(|message| message.contains("has no server that serves links")),
        "the system's own words: {answer}"
    );
}

#[test]
fn the_shells_canvas_stands_its_places_where_the_layout_puts_them() {
    let files = files_json(&app_files());
    let answer = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario": "a canvas of clusters", "width": 1280, "height": 800}"#,
    );
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    let body = answer["body"].as_str().expect("a body");
    eprintln!("shell gaps: {}", answer["gaps"]);
    // The canvas scrolls to its places, and each stands at its point on it rather than in a
    // column under the bar.
    assert!(
        body.contains("data-w=\"Map\"") && body.contains("position:relative;overflow:auto;"),
        "the canvas is a box that scrolls: {body}"
    );
    let placed = body.matches("position:absolute;left:").count();
    assert!(
        placed >= 7,
        "six notes and a terminal each stand at their point on the canvas, {placed} do: {body}"
    );
    // The terminal has no resource the shell can draw: its window's well names its place,
    // for the page's host to fill.
    assert!(body.contains("data-well=\"c-terminal\""), "{body}");
    tilolang_web::app_close(handle(&answer));
}

#[test]
fn an_edit_that_breaks_a_file_is_reported_in_that_file() {
    let mut files = app_files();
    let scenarios = "apps/tl/tasks/0003-today.scenario.tl";
    let text = files.get_mut(scenarios).expect("tasks has scenarios");
    text.push_str("\nscenario \"broken\" { let x = no_such_thing }\n");
    let answer: Json = serde_json::from_str(&tilolang_web::compile_package(
        &files_json(&files),
        "apps/tl/tasks",
    ))
    .expect("JSON answer");
    assert_eq!(answer["ok"], false);
    let diagnostics = answer["diagnostics"].as_array().expect("diagnostics");
    assert!(
        diagnostics.iter().any(|d| d["file"]
            .as_str()
            .is_some_and(|f| f.ends_with("0003-today.scenario.tl"))
            && d["line"].as_u64().is_some_and(|line| line > 1)),
        "{diagnostics:?}"
    );
}

#[test]
fn an_import_no_file_declares_is_named() {
    let files: BTreeMap<String, String> = app_files()
        .into_iter()
        .filter(|(path, _)| path.starts_with("apps/tl/today/"))
        .collect();
    let answer: Json = serde_json::from_str(&tilolang_web::compile_package(
        &files_json(&files),
        "apps/tl/today",
    ))
    .expect("JSON answer");
    assert_eq!(answer["ok"], false);
    assert!(
        answer["message"].as_str().is_some_and(
            |m| m.contains("`use so.tilo.") && m.contains("no package with that app id")
        ),
        "{answer}"
    );
}

#[test]
fn the_playground_runs_one_source_for_two_people() {
    let source = app_files()
        .remove("apps/tl/counter/app.tl")
        .expect("the counter");
    let answer: Json =
        serde_json::from_str(&tilolang_web::playground::compile_and_run(&source)).expect("JSON");
    assert_eq!(answer["ok"], true, "{answer}");
    assert!(answer["alice"]["tree"]["kind"].is_string());
    assert_eq!(answer["online"], true);
}

/// A page keeps a file an action makes of what it holds: a scenario's `File.of_text` stages,
/// and the view that shows it stands in the page.
#[test]
fn the_page_keeps_a_file_an_action_makes() {
    let files = serde_json::json!({
        "apps/tl/slip/app.tl": "app so.tilo.slip \"Slip\" (icon: .file, category: .utility)\n\
             \n\
             type Slip {\n\
             subject: Text\n\
             paper: File\n\
             }\n\
             \n\
             root Slip\n\
             \n\
             default view slip for Slip\n\
             \n\
             view slip(s: Slip) {\n\
             ui.Text(\"{s.paper.name} {s.paper.url}\", role: .body)\n\
             }\n\
             \n\
             scenario \"a slip with its paper\" {\n\
             let s = root Slip\n\
             s.subject = \"The lease\"\n\
             s.paper = File.of_text(\"Lease.md\", \"# Tenancy agreement\")\n\
             }\n",
    })
    .to_string();
    let answer = open(
        &files,
        "apps/tl/slip",
        r#"{"scenario": "a slip with its paper"}"#,
    );
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    let body = answer["body"].as_str().expect("a body");
    assert!(
        body.contains("Lease.md") && body.contains("tilo-blob://"),
        "the file a scenario made stands in the page, with the address its bytes are kept at: {body}"
    );
    tilolang_web::app_close(handle(&answer));
}

/// The text a page's body shows, with its markup and styling taken out.
fn page_text(body: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in body.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The apps of `apps/tl` that open a window of their own show what they are: a page whose root
/// view could not run is the window's shell with nothing in it, which this holds against.
#[test]
fn an_app_with_a_window_shows_its_content_on_the_page() {
    let files = files_json(&app_files());
    // What each window shows of itself, over the scenario it opens on.
    let apps = [
        ("apps/tl/calculator", "Calculator"),
        ("apps/tl/files", "This folder is empty"),
        ("apps/tl/feeds", "A quiet morning in the city"),
        ("apps/tl/photos", "Dawn"),
        ("apps/tl/canvas", "New artwork"),
        ("apps/tl/weather", "The week ahead"),
    ];
    let mut failures = Vec::new();
    for (root, shows) in apps {
        let answer = open(&files, root, "");
        if answer["ok"] != true {
            failures.push(format!("{root}: {}", answer["message"]));
            continue;
        }
        let body = answer["body"].as_str().expect("a body");
        let text = page_text(body);
        eprintln!("{root}: gaps {}, text {text:?}", answer["gaps"]);
        if !text.contains(shows) {
            failures.push(format!(
                "{root}: the page does not show {shows:?}: {text:?}"
            ));
        }
        assert!(tilolang_web::app_close(handle(&answer)));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// An app whose views a host draws itself (a player's card in the shell) has no window of its
/// own: the page is the host, and draws its first view over a new resource, as the shell would.
#[test]
fn an_app_with_no_window_is_drawn_as_a_host_draws_it() {
    let files = files_json(&app_files());
    let answer = open(&files, "apps/tl/playback", "");
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["hosted"], "so.tilo.playback", "{answer}");
    let text = page_text(answer["body"].as_str().expect("a body"));
    for control in ["Play", "Next", "Stop"] {
        assert!(text.contains(control), "{control}: {text:?}");
    }
    assert!(tilolang_web::app_close(handle(&answer)));
}

/// A page opened with a file runs the app's action for its kind, as a shell opens one: the file
/// is the same `File` a chooser gives the action, and the note it makes stands in the page.
#[test]
fn a_page_opened_with_a_file_shows_what_the_app_made_of_it() {
    use base64::Engine as _;
    let files = files_json(&app_files());
    let bytes = base64::engine::general_purpose::STANDARD.encode("# Plan\n\n- one\n");
    let options = serde_json::json!({
        "scenario": "",
        "open": { "name": "plan.md", "bytes": bytes },
    })
    .to_string();
    let answer = open(&files, "apps/tl/notes", &options);
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    assert_eq!(
        answer["scenario"],
        Json::Null,
        "an app opened with a file starts empty, as a first launch does"
    );
    let body = answer["body"].as_str().expect("a body");
    assert!(
        body.contains("Plan") && body.contains("1 word"),
        "the note the file made stands in the page, named by its heading and holding its words: {body}"
    );
    tilolang_web::app_close(handle(&answer));
}

/// A page opened with a link runs the app's `open-link`: a link the app holds nothing for shows
/// the app itself rather than a window that took nothing.
#[test]
fn a_page_opened_with_a_link_runs_the_apps_open_link() {
    let files = files_json(&app_files());
    let options = serde_json::json!({ "scenario": "", "link": "tube:watch?v=unknown" }).to_string();
    let answer = open(&files, "apps/tl/tube", &options);
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    let body = answer["body"].as_str().expect("a body");
    assert!(
        !body.is_empty(),
        "the client's window stands after the link opened nothing it holds"
    );
    tilolang_web::app_close(handle(&answer));
}

#[test]
fn settings_switches_panes_repeatedly() {
    let files = files_json(&app_files());
    let answer = open(
        &files,
        "apps/tl/settings",
        r#"{"width": 1280, "height": 800, "scenario": ""}"#,
    );
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    let h = handle(&answer);
    let set_host: Json = serde_json::from_str(&tilolang_web::app_set_reading(
        h,
        "host-info",
        r#"{"hostname":"This browser","pretty_name":"Web","kernel":"web","arch":"wasm32","uptime":"unknown","model":"","cpu":"unknown","memory_bytes":0,"firmware":""}"#,
    ))
    .unwrap();
    assert_eq!(set_host["ok"], true, "{set_host}");
    let set_dev: Json = serde_json::from_str(&tilolang_web::app_set_reading(
        h,
        "session:devices",
        r#"{"devices":[{"id":"d1","label":"Desktop","online":true,"nearby":false,"local":false,"display":true,"wakeable":false,"audio_output":false,"seen_ms":1760003600000,"storage":[]}],"access":[],"playing":null,"chosen":null,"sounds":[],"routes":[],"asks":[],"signed_in":true,"workspace":"w1","workspaces":[{"key":"w1","name":"Tilo"}],"refused":""}"#,
    ))
    .unwrap();
    assert_eq!(set_dev["ok"], true, "{set_dev}");
    let set_cat: Json =
        serde_json::from_str(&tilolang_web::app_set_catalogue_actions(h, "[]")).unwrap();
    assert_eq!(set_cat["ok"], true, "{set_cat}");
    let mut current_html = answer["body"].as_str().expect("body").to_owned();
    let patches_html = |v: &Json| -> String {
        v["patches"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                p["replace"]["html"]
                    .as_str()
                    .or_else(|| p["insert"]["html"].as_str())
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    current_html.push_str(&patches_html(&set_host));
    current_html.push_str(&patches_html(&set_dev));
    let (themes_id, themes_t) =
        element(&current_html, "activate", "key:item:themes").expect("Themes nav item");
    let (shell_id, shell_t) =
        element(&current_html, "activate", "key:item:shell").expect("Shell nav item");
    let (models_id, models_t) =
        element(&current_html, "activate", "key:item:agent_models").expect("Agent models nav item");

    let r1 = act(h, themes_id, themes_t.as_deref(), "\"activate\"");
    assert_eq!(r1["ok"], true, "{r1}");
    let s1 = r1.to_string();
    assert!(
        s1.contains("Installed theme packages"),
        "1st click (Themes) failed: {s1}"
    );

    let r2 = act(h, shell_id, shell_t.as_deref(), "\"activate\"");
    assert_eq!(r2["ok"], true, "{r2}");
    let s2 = r2.to_string();
    assert!(
        s2.contains("h2") && !s2.contains("Installed theme packages"),
        "2nd click (Shell) failed: {s2}"
    );

    let r3 = act(h, models_id, models_t.as_deref(), "\"activate\"");
    assert_eq!(r3["ok"], true, "{r3}");
    let s3 = r3.to_string();
    assert!(
        s3.contains("ChatGPT") || s3.contains("API key") || s3.contains("Providers"),
        "3rd click (Agent models) failed: {s3}"
    );
    assert!(tilolang_web::app_close(h));
}

#[test]
fn unified_web_renderer_opens_real_apps_through_ui_registry() {
    let files = files_json(&app_files());
    for root in [
        "apps/tl/tasks",
        "apps/tl/notes",
        "apps/tl/gallery",
        "apps/tl/settings",
    ] {
        let raw = tilolang_web::web_open_app(
            &files,
            root,
            r#"{"width": 1280, "height": 800, "dark": true}"#,
        );
        let answer: Json = serde_json::from_str(&raw).expect("valid JSON");
        assert_eq!(answer["ok"], true, "{root}: {}", answer["message"]);
        let body = answer["body"].as_str().expect("body string");
        let css = answer["css"].as_str().expect("css string");
        assert!(body.contains("w-root"), "{root}: missing w-root");
        assert!(
            body.len() > 200,
            "{root}: body too small ({} bytes)",
            body.len()
        );
        assert!(
            css.contains("--tilo-accent"),
            "{root}: missing theme tokens in css"
        );
        let h = u32::try_from(answer["handle"].as_u64().expect("handle")).expect("u32 handle");
        assert!(tilolang_web::web_close_app(h));
    }
}

#[test]
fn desktop_and_calculator_keep_their_specialized_controls_on_the_page() {
    let files = files_json(&app_files());
    let desktop = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"the macos preset","width":1280,"height":800}"#,
    );
    assert_eq!(desktop["ok"], true, "{}", desktop["message"]);
    let body = desktop["body"].as_str().expect("a body");
    let dock = body.split_once("w-drag-run").expect("a dock").1;
    assert!(dock.matches("w-magnify tiled").count() >= 4);
    assert!(dock.matches("tile-mark").count() >= 4);
    assert!(tilolang_web::app_close(handle(&desktop)));

    let calculator = open(
        &files,
        "apps/tl/calculator",
        r#"{"width":1280,"height":800}"#,
    );
    let body = calculator["body"].as_str().expect("calculator body");
    assert!(body.contains("w-btn key large") && body.contains("data-fill"));
    assert!(body.contains("data-stack") && body.contains("--pane-min:640px"));
    assert!(body.contains("w-btn key\"") && body.contains(">sin<"));
    let resize = |width| {
        let reply = tilolang_web::app_resize(handle(&calculator), width, 800);
        let resized: Json = serde_json::from_str(&reply).expect("resize response");
        resized["body"].as_str().expect("a resized body").to_owned()
    };
    let narrow = resize(320);
    assert!(narrow.contains("--pane-min:340px"));
    assert!(narrow.contains("Functions") && !narrow.contains(">sin<"));
    let wide = resize(1280);
    assert!(wide.contains(">sin<") && !wide.contains("Functions"));
    assert!(tilolang_web::app_close(handle(&calculator)));
}
