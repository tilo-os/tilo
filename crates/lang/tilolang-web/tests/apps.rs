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

fn button_with_label<'a>(body: &'a str, needle: &str) -> &'a str {
    body.split("<button ")
        .filter_map(|part| part.split_once("</button>").map(|(tag, _)| tag))
        .find(|tag| tag.contains(needle))
        .expect("labelled button")
}

fn button_attr<'a>(tag: &'a str, name: &str) -> &'a str {
    tag.split_once(&format!(r#"{name}=""#))
        .expect("button attribute")
        .1
        .split_once('"')
        .expect("closing attribute quote")
        .0
}

fn fire(handle: u32, tag: &str) -> Json {
    let attr = |name: &str| button_attr(tag, name);
    let mut cmd = serde_json::json!({"kind":"fire","key":attr("data-k"),"event":attr("data-ev")});
    // A NavList handles selection on behalf of its items. Each button supplies
    // its own value to the shared handler, just as in tilolang-view.mjs.
    if let Some(name) = ["data-ev-val", "data-val"]
        .into_iter()
        .find(|name| tag.contains(&format!("{name}=\"")))
    {
        cmd.as_object_mut()
            .expect("fire command")
            .insert("value".to_owned(), Json::String(attr(name).to_owned()));
    }
    let res: Json = serde_json::from_str(&tilolang_web::web_act(handle, &cmd.to_string()))
        .expect("event response");
    assert_eq!(res.get("ok"), Some(&Json::Bool(true)), "{res}");
    res
}

fn handle(answer: &Json) -> u32 {
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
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
fn video_reserves_the_player_frame_before_media_loads() {
    fn target(tag: &str) -> &str {
        tag.split_once(r#"data-record=""#)
            .expect("command target")
            .1
            .split('"')
            .next()
            .unwrap()
    }

    let answer = open(
        &files_json(&app_files()),
        "apps/tl/video",
        r#"{"scenario":"a video playing","width":390,"height":844}"#,
    );
    let body = answer["body"].as_str().expect("video page");
    assert_eq!(body.matches(r#"<header class="w-nav-head">"#).count(), 1);
    assert_eq!(body.matches(r#"class="w-overflow-menu""#).count(), 1);
    assert!(body.contains(r#"data-a="back""#));
    let library = button_with_label(body, ">Create playlist…<");
    let clip = button_with_label(body, r#"aria-label="Play from the beginning""#);
    assert_ne!(target(library), target(clip));
    let (before, _) = body
        .split_once(r#"<video class="w-video-el""#)
        .expect("player");
    let (_, frame) = before
        .rsplit_once(r#"<div class="w-layer""#)
        .expect("frame");
    let ratio = frame
        .split_once("aspect-ratio:")
        .expect("player aspect")
        .1
        .split(';')
        .next()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert!((ratio - 16.0 / 9.0).abs() < 0.001);
    let h = handle(&answer);
    let opened = fire(h, button_with_label(body, ">Library<"));
    let page = opened["body"].as_str().expect("library open");
    let (player, inspector) = page.split_once("w-nav-inspector").expect("clip inspector");
    assert!(player.contains("w-video-el"));
    assert!(inspector.contains("Remove from queue"));
    let shared = fire(h, button_with_label(inspector, ">Shared<"));
    let page = shared["body"].as_str().expect("shared library");
    let (_, inspector) = page
        .split_once("w-nav-inspector")
        .expect("shared inspector");
    assert!(inspector.contains("Harbour approach"));
    assert!(inspector.contains("1:08"));
    let row = inspector
        .split_once(r#"class="w-list-row interactive""#)
        .expect("bookmark row")
        .1
        .split_once('>')
        .expect("row attributes")
        .0;
    let jumped = fire(h, row);
    let page = jumped["body"].as_str().expect("bookmark selected");
    assert!(!page.contains("w-nav-inspector"));
    assert!(page.contains("w-video-el"));
    let reopened = fire(h, button_with_label(page, ">Library<"));
    let page = reopened["body"].as_str().expect("library reopened");
    assert!(page.contains("w-nav-inspector"));
    let closed = fire(h, button_with_label(page, ">Library<"));
    let page = closed["body"].as_str().expect("library closed");
    assert!(!page.contains("w-nav-inspector"));
    assert!(page.contains("w-video-el"));
    tilolang_web::app_close(handle(&answer));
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
    let transport = body
        .split('<')
        .find(|tag| tag.starts_with("div class=\"w-media-transport\""))
        .expect("player");
    let key = transport
        .split_once("data-k=\"")
        .expect("player key")
        .1
        .split('"')
        .next()
        .expect("key");
    assert!(
        transport.contains("data-medium=\"pkg:media/first-light.wav\""),
        "{transport}"
    );
    let h = handle(&answer);
    assert!(tilolang_web::web_media(h, "pkg:media/first-light.wav").is_empty());
    assert_eq!(
        tilolang_web::web_media(h, key),
        include_bytes!("../../../../apps/tl/music/media/first-light.wav").as_slice()
    );
    let pause = body
        .split('<')
        .find(|tag| tag.contains("data-ev=\"act_play_pause\""))
        .expect("pause button");
    let paused = fire(h, pause);
    assert!(
        paused["body"]
            .as_str()
            .expect("paused")
            .contains("data-playing=\"false\"")
    );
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
    assert!(tilolang_web::web_media(h, key).is_empty());
}

#[test]
fn contacts_reads_a_kept_portrait_only_through_the_live_avatar() {
    use base64::Engine as _;
    let mut files = app_files();
    let card = files
        .get_mut("apps/tl/contacts/0005-a-contact.scenario.tl")
        .expect("scenario");
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a9X8AAAAASUVORK5CYII=";
    *card = card.replace(
        "Contact(",
        &format!(r#"Contact(photo: File.of_bytes("avatar.png", Bytes.from_base64("{png}")).url, "#),
    );
    let answer = open(
        &files_json(&files),
        "apps/tl/contacts",
        r#"{"scenario":"a contact","width":390,"height":844}"#,
    );
    let page = handle(&answer);
    let body = answer["body"].as_str().expect("contact card");
    let (before, after) = body.split_once("data-portrait=\"").expect("portrait");
    let hash = after.split('"').next().expect("hash");
    let key = before
        .rsplit_once("data-k=\"")
        .expect("avatar key")
        .1
        .split('"')
        .next()
        .expect("key");
    assert!(!body.contains(png));
    assert!(tilolang_web::web_media(page, hash).is_empty());
    assert_eq!(
        tilolang_web::web_media(page, key),
        base64::engine::general_purpose::STANDARD
            .decode(png)
            .expect("png")
    );
    assert!(tilolang_web::app_close(page));
    assert!(tilolang_web::web_media(page, key).is_empty());
}

#[test]
fn contacts_offers_real_call_text_and_email_destinations_on_the_web() {
    let answer = open(
        &files_json(&app_files()),
        "apps/tl/contacts",
        r#"{"scenario":"a contact","width":390,"height":844}"#,
    );
    let page = handle(&answer);
    let body = answer["body"].as_str().expect("contact card");
    for (address, label) in [
        ("tel:+442079460018", "Call"),
        ("sms:+442079460018", "Text"),
        ("mailto:ada@example.org", "Write"),
    ] {
        assert!(
            body.split("<a ").any(|part| {
                part.split_once("</a>").is_some_and(|(link, _)| {
                    link.contains(&format!(r#"href="{address}""#))
                        && link.contains("data-link-action")
                        && link.ends_with(&format!(">{label}</span>"))
                        && !link.contains("target=")
                })
            }),
            "{label} should open {address}"
        );
    }
    assert!(tilolang_web::app_close(page));
}

#[test]
fn calendar_shortcuts_open_and_close_locally_with_their_key_legends() {
    let answer = open(
        &files_json(&app_files()),
        "apps/tl/calendar",
        r#"{"scenario":"a week of work","width":1050,"height":760}"#,
    );
    let page = handle(&answer);
    let help = answer["body"]
        .as_str()
        .expect("calendar")
        .split('<')
        .find(|tag| {
            tag.starts_with("button ") && tag.contains(r#"aria-label="Keyboard shortcuts""#)
        })
        .expect("shortcut button");
    let opened = fire(page, help);
    assert_eq!(opened["pressed"], serde_json::json!([]));
    let dialog = opened["body"]
        .as_str()
        .expect("calendar with help")
        .split_once(r#"role="dialog" aria-modal="true""#)
        .expect("modal help")
        .1;
    let (body, actions) = dialog.split_once("w-modal-actions").expect("actions");
    assert!(body.contains(r#"class="w-key-hints" role="list""#));
    assert_eq!(body.matches(r#"role="listitem""#).count(), 13);
    assert_eq!(body.matches(r#"<kbd class="w-kbd">"#).count(), 14);
    assert!(body.contains(r#"<kbd class="w-kbd">M</kbd>"#));
    assert!(body.contains("Month view"));
    assert!(body.contains("Previous or next period"));
    assert!(body.contains("Show this reference"));
    let close = actions
        .split('<')
        .find(|tag| tag.starts_with("button ") && tag.contains(r#"data-ev="act_secondary""#))
        .expect("Close");
    let closed = fire(page, close);
    assert_eq!(closed["pressed"], serde_json::json!([]));
    assert!(
        !closed["body"]
            .as_str()
            .expect("calendar")
            .contains("w-modal-backdrop")
    );
    tilolang_web::app_close(page);
}

#[test]
fn compact_calendar_toolbar_carries_the_selected_day_into_the_event() {
    fn button<'a>(reply: &'a Json, marker: &str) -> &'a str {
        reply
            .get("body")
            .expect("body")
            .as_str()
            .expect("Calendar")
            .split('<')
            .find(|tag| tag.starts_with("button ") && tag.contains(marker))
            .expect("Calendar button")
    }
    let files = files_json(&app_files());
    let answer = open(
        &files,
        "apps/tl/calendar",
        r#"{"scenario":"a week of work","width":360,"height":740}"#,
    );
    let page = handle(&answer);
    let month = fire(page, button(&answer, r#"aria-label="Next month""#));
    let first = fire(page, button(&month, "-15T"));
    let cell = button(&first, "-16T");
    let day = cell
        .split_once(r#"data-val=""#)
        .expect("day value")
        .1
        .split_once('T')
        .expect("dated cell")
        .0;
    let selected = fire(page, cell);
    let body = selected
        .get("body")
        .expect("body")
        .as_str()
        .expect("selected month");
    assert!(body.contains(&format!(r#"w-timeline-cell selected"><{cell}"#)));
    // The period bar should not duplicate the window's primary action.
    assert_eq!(body.matches(r#"title="New event ("#).count(), 1);
    let opened = fire(page, button(&selected, r#"title="New event ("#));
    let calls = opened
        .get("pressed")
        .expect("pressed")
        .as_array()
        .expect("creation request");
    assert_eq!(calls.len(), 1);
    let request = calls.first().expect("one event");
    assert_eq!(request.get("action"), Some(&Json::from("new_event")));
    assert_eq!(request.pointer("/argument/day"), Some(&Json::from(day)));
    assert!(
        request.pointer("/argument/at").is_some_and(Json::is_string),
        "a timed event"
    );
    let starts = opened
        .get("body")
        .expect("body")
        .as_str()
        .expect("editor")
        .split('<')
        .find(|tag| tag.starts_with("input ") && tag.contains(r#"aria-label="Starts""#))
        .expect("Starts field");
    assert!(starts.contains(&format!(r#"value="{day}""#)));
    tilolang_web::app_close(page);
}

#[test]
fn calendar_pickers_schedule_in_the_event_zone_across_midnight() {
    let mut files = app_files();
    let scenario = files
        .get_mut("apps/tl/calendar/0006-a-new-event.scenario.tl")
        .expect("new event");
    *scenario = scenario.replace("Event(", r#"Event(timezone: "Europe/Berlin","#);
    let files = files_json(&files);
    let mut answer = open(
        &files,
        "apps/tl/calendar",
        r#"{"scenario":"a new event","width":360,"height":740}"#,
    );
    let page = handle(&answer);
    for (index, input, action, expected) in [
        (
            0,
            "2026-07-04",
            "change_day",
            ["2026-07-04", "14:00", "2026-07-04", "15:00"],
        ),
        (
            1,
            "23:30",
            "change_clock",
            ["2026-07-04", "23:30", "2026-07-05", "00:30"],
        ),
        (
            3,
            "02:15",
            "change_clock",
            ["2026-07-04", "23:30", "2026-07-05", "02:15"],
        ),
    ] {
        let fields = |body: &str| {
            body.split(r#"class="w-date-time""#)
                .skip(1)
                .flat_map(|group| {
                    group
                        .split("</div>")
                        .next()
                        .expect("group")
                        .split("<input ")
                        .skip(1)
                })
                .map(|tag| {
                    let attr = |name: &str| {
                        tag.split_once(&format!("{name}=\""))
                            .expect("attribute")
                            .1
                            .split('"')
                            .next()
                            .expect("value")
                            .to_owned()
                    };
                    (attr("data-k"), attr("value"))
                })
                .collect::<Vec<_>>()
        };
        let controls = fields(answer["body"].as_str().expect("editor"));
        let (key, _) = controls.get(index).expect("picker");
        let cmd = serde_json::json!({"kind":"edit","key":key,"text":input});
        answer =
            serde_json::from_str(&tilolang_web::web_act(page, &cmd.to_string())).expect("response");
        assert_eq!(answer["pressed"][0]["action"], action);
        let values: Vec<_> = fields(answer["body"].as_str().expect("editor"))
            .into_iter()
            .map(|(_, value)| value)
            .collect();
        assert_eq!(values, expected);
    }
    tilolang_web::app_close(page);
    let all_day = open(&files, "apps/tl/calendar", r#"{"scenario":"an event"}"#);
    assert!(
        !all_day["body"]
            .as_str()
            .expect("editor")
            .contains(r#"type="time""#)
    );
    tilolang_web::app_close(handle(&all_day));
}

#[test]
fn calendar_midnight_stays_on_the_selected_date_across_new_year() {
    let mut files = app_files();
    files.insert(
        "apps/tl/calendar/0006-a-new-event.scenario.tl".to_owned(),
        r#"scenario "a new event" -> Event {
    let anchor = Time.from_wall("floating", "2027-01-16T12:00:00") ?? Time("1970-01-01T00:00:00Z")
    let late = Time.from_wall("floating", "2026-12-31T23:55:00") ?? anchor
    let start = quarter_on(anchor, late)
    let wall = start.wall("floating") ?? ""
    calendar.events.insert(
        Event(
            title: wall,
            day: start.day(),
            end_day: start.day(),
            start: wall,
            end: (start + 1h).wall("floating") ?? "",
        ),
    )
}
"#
        .to_owned(),
    );
    let answer = open(
        &files_json(&files),
        "apps/tl/calendar",
        r#"{"scenario":"a new event","width":360,"height":740}"#,
    );
    let body = answer
        .get("body")
        .expect("body")
        .as_str()
        .expect("event editor");
    assert!(body.contains(">2027-01-16T00:00:00</h1>"));
    tilolang_web::app_close(handle(&answer));
}

#[test]
fn calendar_browses_the_root_and_describes_only_the_entries_shown() {
    fn html(reply: &Json) -> &str {
        reply["body"].as_str().expect("calendar")
    }

    let files = files_json(&app_files());
    for (locale, month, day, empty, agenda) in [
        (
            "de-DE",
            "Nächster Monat",
            "Nächster Tag",
            "Keine Einträge angezeigt",
            "Für die nächsten drei Wochen werden keine Einträge angezeigt",
        ),
        (
            "en-US",
            "Next month",
            "Next day",
            "No entries shown",
            "No entries shown for the next three weeks",
        ),
    ] {
        for width in [340, 360] {
            let options =
                serde_json::json!({"scenario":"","locale":locale,"width":width,"height":760});
            let start = open(&files, "apps/tl/calendar", &options.to_string());
            let page = handle(&start);
            let browse = |from: &Json, name: &str, action: &str| {
                let before = html(from);
                let button = button_with_label(before, &format!(r#"aria-label="{name}""#));
                let after = fire(page, button);
                let calls = after["pressed"].as_array().expect("commands");
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0]["resource"], "tl:so.tilo.calendar:root-53uahg6d");
                assert!(calls[0]["action"] == action && calls[0]["opens"] == false);
                let title = |body: &str| {
                    body.split_once(r#"class="w-nav-title">"#)
                        .expect("title")
                        .1
                        .split('<')
                        .next()
                        .unwrap()
                        .to_owned()
                };
                assert_ne!(title(before), title(html(&after)));
                after
            };
            let view = |from: &Json, key: &str| {
                let body = html(from);
                let item = button_with_label(body, &format!(r#"data-nav-key="{key}""#));
                let changed = fire(page, item);
                assert_eq!(changed["pressed"], serde_json::json!([]));
                changed
            };
            assert!(html(&start).contains(empty));
            let picker = html(&start)
                .split_once(r#"class="w-mini-month""#)
                .expect("mini month")
                .1
                .split_once("data-k=\"")
                .expect("picker key")
                .1
                .split('"')
                .next()
                .unwrap();
            let bad = serde_json::json!({"kind":"edit","key":picker,"text":"2027-02-30"});
            let rejected: Json =
                serde_json::from_str(&tilolang_web::web_act(page, &bad.to_string())).unwrap();
            assert_eq!(rejected["pressed"], serde_json::json!([]));
            assert_eq!(html(&start), html(&rejected));
            let next = browse(&start, month, "next_month");
            assert!(html(&next).contains(empty));
            let tomorrow = browse(&view(&next, "day"), day, "next_day");
            assert!(html(&view(&tomorrow, "agenda")).contains(agenda));
            tilolang_web::app_close(page);
        }
    }
}

#[test]
fn calendar_tasks_name_their_source_and_open_tasks_only_on_request() {
    let files = app_files();
    let tree = tilolang_web::files::Tree::read(files.clone()).expect("app sources");
    let (built, _) = tree.compile("apps/tl/calendar").expect("Calendar");
    let (app, imports) = built.split_last().expect("compiled app");
    let surface =
        tilolang_tilo::bundle::Bundle::new(&app.compiled, imports.iter().map(|p| &p.compiled))
            .surface()
            .expect("Calendar surface");
    let fleet: Json =
        serde_json::from_str(include_str!("../../../../apps/tl/calendar/fleet.json")).unwrap();
    assert_eq!(fleet["surface"].as_str().unwrap().as_bytes(), surface);

    // Calendar also opens on its own when the Tasks package is absent from the page.
    let mut without_tasks = files;
    without_tasks.retain(|name, _| !name.starts_with("apps/tl/tasks/"));
    let files = files_json(&without_tasks);
    for (locale, width, today, inbox, empty, launch) in [
        (
            "en-US",
            1280,
            "Today in Calendar",
            "Inbox in Calendar",
            "No Calendar tasks shown",
            "Open Tasks app",
        ),
        (
            "de-DE",
            360,
            "Heute im Kalender",
            "Eingang im Kalender",
            "Keine Kalenderaufgaben angezeigt",
            "Aufgaben-App öffnen",
        ),
    ] {
        let options = serde_json::json!({"scenario":"","locale":locale,"width":width,"height":720});
        let calendar = open(&files, "apps/tl/calendar", &options.to_string());
        let page = handle(&calendar);
        let select = |from: &Json, key: &str| {
            let button = button_with_label(
                from["body"].as_str().unwrap(),
                &format!(r#"data-nav-key="{key}""#),
            );
            let shown = fire(page, button);
            assert_eq!(shown["pressed"], serde_json::json!([]));
            shown
        };
        let first = select(&calendar, "tasks");
        let second = select(&first, "inbox");
        let third = select(&second, "today");
        for (shown, heading) in [(&first, today), (&second, inbox), (&third, today)] {
            let body = shown["body"].as_str().unwrap();
            assert!(body.contains(heading), "missing {heading}");
            assert!(body.contains(empty), "missing {empty}");
            assert!(!body.contains("Nothing in "));
            let links = body
                .split("<button ")
                .filter_map(|s| s.split_once("</button>"))
                .filter(|(b, _)| b.contains(launch));
            assert_eq!(links.count(), 1, "one {launch}");
        }
        let button = button_with_label(third["body"].as_str().unwrap(), launch);
        let opened = fire(page, button);
        let calls = opened["pressed"].as_array().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["app"], "so.tilo.session");
        assert_eq!(calls[0]["provider"], "so.tilo.session");
        assert_eq!(calls[0]["resource"], "desktop:chrome");
        assert_eq!(calls[0]["action"], "open-app");
        assert_eq!(calls[0]["argument"]["app"], "so.tilo.tasks");
        assert!(tilolang_web::web_close_app(page));
    }

    let calendar = open(
        &files,
        "apps/tl/calendar",
        r#"{"scenario":"a task","locale":"en-US","width":1280,"height":840}"#,
    );
    let page = handle(&calendar);
    // The scenario opens the task document over Calendar's navigation.
    let detail = calendar["body"].as_str().unwrap();
    assert!(detail.contains("Draft the release notes"));
    assert!(detail.contains("Book the room"));
    let calendar: Json =
        serde_json::from_str(&tilolang_web::web_act(page, r#"{"kind":"back"}"#)).unwrap();
    assert!(calendar["ok"] == true && calendar["pressed"] == serde_json::json!([]));
    let nav = button_with_label(
        calendar["body"].as_str().unwrap(),
        r#"data-nav-key="tasks""#,
    );
    let task_list = fire(page, nav);
    assert_eq!(task_list["pressed"], serde_json::json!([]));
    let project = button_with_label(task_list["body"].as_str().unwrap(), "Website");
    let project = fire(page, project);
    assert_eq!(project["pressed"], serde_json::json!([]));
    let body = project["body"].as_str().unwrap();
    assert!(body.contains("Website in Calendar"));
    assert!(body.contains("Draft the release notes"));
    assert!(body.contains("Book the room"));
    assert!(!body.contains("No Calendar tasks shown"));
    assert!(tilolang_web::web_close_app(page));
}

#[test]
fn compact_calendar_keeps_a_visible_title_when_switching_to_day() {
    let files = files_json(&app_files());
    let answer = open(
        &files,
        "apps/tl/calendar",
        r#"{"scenario":"a week of work","width":390,"height":720}"#,
    );
    let page = handle(&answer);
    let body = answer["body"].as_str().expect("month");
    let button = body
        .split_once(">Day</span>")
        .expect("day view")
        .0
        .rsplit("<button ")
        .next()
        .expect("day action");
    let opened = fire(page, button);
    let day = opened["body"].as_str().expect("day");
    assert!(day.contains("mode-day"));
    let title = day
        .split_once(r#"<h1 class="w-nav-title">"#)
        .expect("day title")
        .1
        .split('<')
        .next()
        .expect("date");
    assert!(!title.trim().is_empty());
    tilolang_web::app_close(page);
}

fn check_calendar_entry(page: u32, html: &str) {
    use serde_json::json;
    fn entry(body: &str) -> &str {
        body.split('<')
            .find(|tag| tag.starts_with("input ") && tag.contains("data-entry-cancel"))
            .expect("cancellable quick entry")
    }
    fn body(reply: &Json) -> &str {
        reply
            .get("body")
            .and_then(Json::as_str)
            .expect("Calendar HTML")
    }
    fn actions(reply: &Json) -> &[Json] {
        reply
            .get("pressed")
            .and_then(Json::as_array)
            .expect("Calendar action list")
    }
    let input = entry(html);
    assert!(input.contains("data-submit") && input.contains("New event"));
    let key = input
        .split_once("data-k=\"")
        .expect("key")
        .1
        .split_once('"')
        .expect("end of key")
        .0;
    let act = |cmd: Json| {
        let reply: Json =
            serde_json::from_str(&tilolang_web::web_act(page, &cmd.to_string())).expect("reply");
        assert!(
            reply
                .get("ok")
                .and_then(Json::as_bool)
                .expect("Calendar command status"),
            "Calendar command failed: {:?}",
            reply.get("message")
        );
        reply
    };
    let edit = |text| act(json!({"kind":"edit", "key":key, "mode":"edit", "text":text}));
    let typed = edit("Tentative rehearsal");
    assert!(entry(body(&typed)).contains("Tentative rehearsal"));
    let cancelled = act(json!({"kind":"fire", "key":key, "event":"cancel"}));
    assert!(
        actions(&cancelled).is_empty(),
        "cancel must issue no actions"
    );
    let clear = body(&cancelled);
    assert!(entry(clear).contains(r#"value="""#));
    assert!(!clear.contains("Tentative rehearsal"));
    for line in ["Lighting Friday 3pm", "Doors Friday 6pm"] {
        edit(line);
        let sent = act(json!({"kind":"fire","key":key,"event":"submit","value":line}));
        let calls = actions(&sent);
        assert_eq!(calls.len(), 1);
        let call = calls.first().expect("one quick add action");
        assert_eq!(
            call.get("action").expect("Calendar action name"),
            "quick_add"
        );
        let argument = call.get("argument").expect("quick add argument");
        assert_eq!(argument.get("line").expect("quick add line"), line);
        assert!(entry(body(&sent)).contains(r#"value="""#));
    }
}

#[test]
fn calendar_mini_month_tracks_the_timeline_and_marks_later_occurrences() {
    let answer = open(
        &files_json(&app_files()),
        "apps/tl/calendar",
        r#"{"scenario":"a week of work","width":1050,"height":760}"#,
    );
    let page = handle(&answer);
    let body = answer["body"].as_str().expect("calendar");
    let key = body
        .split_once(r#"class="w-mini-month""#)
        .expect("navigator")
        .1
        .split_once("data-k=\"")
        .expect("picker key")
        .1
        .split('"')
        .next()
        .expect("key");
    let pick = |date: &str| -> Json {
        let command = serde_json::json!({"kind":"edit","key":key,"text":date});
        serde_json::from_str(&tilolang_web::web_act(page, &command.to_string()))
            .expect("day change")
    };
    // The original standup was in June. This week contains only repeats.
    let july = pick("2026-07-15");
    assert_eq!(july["pressed"][0]["action"], "go_to_day");
    let html = july["body"].as_str().expect("July");
    let day = |date: &str| {
        html.split('<')
            .find(|tag| tag.contains("w-mini-day") && tag.contains(date))
            .expect("day")
    };
    assert!(day("2026-07-15").contains("data-marked"));
    assert!(!day("2026-07-18").contains("data-marked"));
    for (date, next) in [("2026-07-15", july), ("2026-08-01", pick("2026-08-01"))] {
        let html = next["body"].as_str().expect("calendar");
        assert!(html.split('<').any(|tag| tag.contains("w-mini-day")
            && tag.contains(date)
            && tag.contains(r#"aria-pressed="true""#)));
        let selected = html
            .split_once("w-timeline-cell selected")
            .expect("selected day")
            .1
            .split("</time>")
            .next()
            .expect("time");
        assert!(selected.contains(date));
    }
    tilolang_web::app_close(page);
}

#[test]
fn calendar_week_opens_the_selected_day_and_its_recurring_event() {
    let files = files_json(&app_files());
    let answer = open(
        &files,
        "apps/tl/calendar",
        r#"{"scenario":"a week of work","width":1050,"height":760}"#,
    );
    let page = handle(&answer);
    let body = answer["body"].as_str().expect("calendar");
    let week = body
        .split_once(">Week</span>")
        .expect("week view")
        .0
        .rsplit("<button ")
        .next()
        .expect("week action");
    let grid = fire(page, week);
    let html = grid["body"].as_str().expect("week");
    check_calendar_entry(page, html);
    let index = html
        .split("class=\"w-timeline-col\"")
        .skip(1)
        .position(|col| col.contains(">Standup</span>"))
        .expect("a standup in the week");
    let header = html
        .split('<')
        .filter(|tag| tag.starts_with("button class=\"w-timeline-date\""))
        .nth(index)
        .expect("weekday");
    let date = html
        .split("class=\"w-timeline-heading\" data-day=\"")
        .nth(index + 1)
        .expect("date")
        .split('"')
        .next()
        .expect("day");
    let opened = fire(page, header);
    let day = opened["body"].as_str().expect("day");
    assert!(day.contains("mode-day"));
    assert!(day.contains(&format!(r#"data-period="{date}""#)));
    let event = day
        .split('<')
        .find(|tag| tag.contains("w-timeline-block ") && tag.contains("Standup"))
        .expect("standup");
    let detail = fire(page, event);
    assert!(
        detail["body"]
            .as_str()
            .expect("event")
            .contains(">Standup</h1>")
    );
    tilolang_web::app_close(page);
}

#[test]
fn an_undated_task_in_today_does_not_inherit_the_last_due_day() {
    let files = files_json(&app_files());
    let page = open(
        &files,
        "apps/tl/tasks",
        r#"{"scenario":"today","width":1050,"height":760,"viewerId":"ada","viewerName":"Ada"}"#,
    );
    let body = page["body"].as_str().expect("today");
    let priority = body
        .split("<label ")
        .filter_map(|label| label.split_once("</label>"))
        .find(|(label, _)| label.contains(r#"aria-label="Call the landlord about the boiler""#))
        .expect("high priority task");
    assert!(priority.0.contains("tone-warning"));
    let (_, after_due) = body.split_once("Order boxes and tape").expect("dated row");
    let (heading, _) = after_due
        .split_once("Sort the paper mail")
        .expect("assigned row");
    assert!(heading.contains(">No date</h3>"), "{heading}");
    tilolang_web::web_close_app(handle(&page));
}

#[test]
fn task_attachment_opens_and_detaches_independently() {
    let mut files = app_files();
    files.insert(
        "apps/tl/tasks/task-attachment.scenario.tl".to_owned(),
        r#"scenario "a lease" -> Task {
    tasks.numbers += 1
    tasks.items.insert(Task(
        number: 1,
        title: "Review the lease",
        attachments: [File.of_text("Mill Lane lease agreement.txt", "Lease")],
    ))
}"#
        .to_owned(),
    );
    let page = open(
        &files_json(&files),
        "apps/tl/tasks",
        r#"{"scenario":"a lease","width":320,"height":568}"#,
    );
    let h = handle(&page);
    let body = page["body"].as_str().expect("task");
    let open = button_with_label(body, "Mill Lane lease agreement");
    assert!(open.contains("<span>.txt</span>"));
    let remove = button_with_label(body, "Remove Mill Lane lease agreement.txt");
    assert_eq!(fire(h, open)["pressed"][0]["action"], "open_attachment");
    let detached = fire(h, remove);
    assert_eq!(detached["pressed"][0]["action"], "detach");
    assert!(
        !detached["body"]
            .as_str()
            .expect("updated task")
            .contains("Mill Lane")
    );
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn a_task_ticked_on_the_page_is_done_in_the_next_render() {
    fn haircut(body: &str) -> Option<&str> {
        body.split("<input ")
            .filter_map(|input| input.split_once('>'))
            .map(|(attrs, _)| attrs)
            .find(|attrs| attrs.contains(r#"aria-label="Book a haircut""#))
    }
    let files = files_json(&app_files());
    let answer = open(&files, "apps/tl/tasks", r#"{"scenario": "a busy week"}"#);
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    let handle = handle(&answer);
    let body = answer["body"].as_str().expect("a body");
    let checkbox = haircut(body).expect("a task to tick");
    assert!(checkbox.contains("w-row-check") && !checkbox.contains(" checked"));
    let day = tilo_ui_base::format::day_fact_today("2026-06-30".parse().expect("a date"), None);
    let heading = format!(r#"<time datetime="2026-06-30">{}</time>"#, day.text);
    assert_eq!(body.matches(&heading).count(), 1);
    assert!(!body.contains(">2026-06-30<"));
    let overview = body
        .split_once("w-nav-overview")
        .expect("overview")
        .1
        .split_once("w-nav-pane-body")
        .expect("header")
        .0;
    assert!(overview.contains("w-view-tabs") && overview.contains("w-overflow-menu"));
    let acted = fire(handle, checkbox);
    let changed = acted["body"].as_str().expect("updated body");
    assert!(changed.contains("w-row-check") && changed != body);
    assert!(
        haircut(changed).is_none_or(|attrs| attrs.contains(" checked")),
        "{changed}"
    );
    tilolang_web::app_close(handle);
}

#[test]
fn files_offers_the_selected_items_location_for_copying() {
    let answer = open(
        &files_json(&app_files()),
        "apps/tl/files",
        r#"{"scenario":"a folder with a selection","width":1280,"height":800}"#,
    );
    let body = answer["body"].as_str().expect("files");
    let inspector = body.split_once("<dt>Location</dt>").expect("location").1;
    let location = inspector.split_once("</dd>").expect("location value").0;
    assert!(location.contains(r#"data-copy-text="~/Field guide""#));
    assert_eq!(body.matches("data-copy-text=").count(), 1);
    // The selection is on this device. Its parent in the breadcrumb must
    // open Home, even when the workspace also has a folder called Field guide.
    let home = body
        .split_once(r#"<nav class="w-breadcrumb""#)
        .expect("folder trail")
        .1
        .split_once("</nav>")
        .unwrap()
        .0
        .split("<button ")
        .find(|tag| tag.contains(">Home</button>"))
        .expect("device home");
    let changed = fire(handle(&answer), home);
    let parent = changed["body"].as_str().expect("parent folder");
    assert!(parent.contains(r#"aria-current="page">Home</span>"#));
    assert!(!parent.contains("Where the tide turns"));
    tilolang_web::app_close(handle(&answer));
}

#[test]
fn document_toolbar_menus_reach_their_choices() {
    let files = files_json(&app_files());
    for (app, scenario, title, choice) in [
        ("notes", "a week of notes", "Text style", "Heading 1"),
        ("word-processor", "a letter", "100%", "125%"),
    ] {
        let page = open(
            &files,
            &format!("apps/tl/{app}"),
            &serde_json::json!({"scenario":scenario, "width":1280, "height":800}).to_string(),
        );
        let h = handle(&page);
        let body = page["body"].as_str().expect("document");
        let key = body
            .split('<')
            .find(|tag| {
                tag.starts_with("button ") && tag.contains(&format!(r#"aria-label="{title}""#))
            })
            .and_then(|tag| tag.split_once(r#"data-menu-toggle=""#))
            .and_then(|(_, key)| key.split('"').next())
            .expect("document toolbar menu");
        let cmd = serde_json::json!({"kind":"menu_toggle","key":key});
        let opened: Json =
            serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("menu");
        let item = opened["body"]
            .as_str()
            .expect("document with menu")
            .split("<button ")
            .filter_map(|part| part.split_once("</button>").map(|(button, _)| button))
            .find(|tag| tag.contains(&format!(">{choice}<")))
            .expect("toolbar menu option");
        if app == "word-processor" {
            assert!(item.contains(r#"role="menuitemcheckbox""#));
            assert!(item.contains(r#"aria-checked="false""#));
        } else {
            assert!(item.contains(r#"role="menuitem""#));
            assert!(!item.contains("aria-checked"));
        }
        let result = fire(h, item);
        let changed = result["body"].as_str().expect("document after selection");
        assert!(!changed.contains(&format!(r#"data-menu-for="{key}""#)));
        if app == "word-processor" {
            assert!(changed.contains(r#"aria-label="125%""#));
            for host in [
                r#"textarea class="w-block-editor""#,
                r#"div class="w-block-prose""#,
            ] {
                let tag = changed
                    .split('<')
                    .find(|tag| tag.starts_with(host))
                    .and_then(|part| part.split_once('>'))
                    .expect("letter editor")
                    .0;
                assert!(tag.contains("--tilo-document-zoom:1.25"), "{tag}");
            }
        }
        assert!(tilolang_web::web_close_app(h));
    }
}

#[test]
fn a_notes_inline_tag_field_cancels_without_creating_a_tag() {
    use serde_json::json;
    let page = open(
        &files_json(&app_files()),
        "apps/tl/notes",
        r#"{"scenario":"a first note","width":390,"height":844}"#,
    );
    let h = handle(&page);
    let initial = page["body"].as_str().expect("note");
    let editing = fire(h, button_with_label(initial, "Tag note"));
    let field = editing["body"]
        .as_str()
        .expect("tag editor")
        .split('<')
        .find(|tag| tag.starts_with("input ") && tag.contains("Tag name"))
        .expect("tag field");
    assert!(field.contains("data-field-cancel") && field.contains("autofocus"));
    let key = button_attr(field, "data-k");
    let act = |cmd: Json| {
        let res: Json =
            serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("tag edit");
        assert_eq!(res["ok"], true, "{res}");
        res
    };
    let edited = act(json!({"kind":"edit","key":key,"mode":"edit","text":"Greenhouse"}));
    assert!(
        edited["body"]
            .as_str()
            .expect("draft")
            .contains("Greenhouse")
    );
    let cancelled = act(json!({"kind":"fire","key":key,"event":"cancel"}));
    let body = cancelled["body"].as_str().expect("note after cancelling");
    assert!(body.contains("Tag note") && !body.contains("Greenhouse"));
    assert!(cancelled["pressed"].as_array().expect("actions").is_empty());
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn nested_note_keeps_its_parent_as_a_link_above_the_heading() {
    let first = open(
        &files_json(&app_files()),
        "apps/tl/notes",
        r#"{"scenario":"a nested note","width":390,"height":844}"#,
    );
    let h = handle(&first);
    let body = first["body"].as_str().expect("note");
    let path = body
        .split_once(r#"<nav class="w-breadcrumb""#)
        .and_then(|(_, after)| after.split_once("</nav>"))
        .expect("path to note")
        .0;
    assert!(path.contains("data-parents"));
    assert!(path.contains(r#"aria-current="page">Groceries"#));
    let home = button_with_label(path, "Home");
    assert!(home.contains(r#"data-ev="activate""#));
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn the_compact_notebook_previews_nested_notes_without_changing_the_open_document() {
    let answer = open(
        &files_json(&app_files()),
        "apps/tl/notes",
        r#"{"scenario":"a week of notes","width":390,"height":844}"#,
    );
    let page = handle(&answer);
    let check = |body: &str, compact| {
        assert!(body.contains("Ship the offline editor"));
        assert!(body.contains("Monday") && body.contains("Tuesday"));
        assert_eq!(body.contains("Ada is on the sync bug."), compact);
        assert_eq!(body.contains("The importer handles tables now."), compact);
    };
    check(answer["body"].as_str().unwrap(), true);
    for width in [1280, 320] {
        let reply = tilolang_web::app_resize(page, width, 800);
        let resized: Json = serde_json::from_str(&reply).expect("resize response");
        check(resized["body"].as_str().unwrap(), width == 320);
    }
    tilolang_web::app_close(page);
}

#[test]
fn the_notebook_can_switch_from_a_document_to_its_pinned_collection() {
    let files = files_json(&app_files());
    let answer = open(&files, "apps/tl/notes", r#"{"scenario":"a week of notes"}"#);
    assert_eq!(answer["ok"], true, "{}", answer["message"]);
    let page = handle(&answer);
    let updated = fire(page, nav_item(&answer, "Pinned"));
    let pinned = nav_item(&updated, "Pinned");
    assert!(pinned.contains("aria-current=\"page\""));
    let shown = updated["body"].as_str().expect("collection");
    let list = shown
        .split_once("Pinned notes")
        .expect("pinned collection")
        .1;
    assert!(list.contains("Q3 plan") && list.contains("Lentil soup"));
    assert!(!list.contains("Groceries"));
    let document = fire(page, pinned);
    assert!(!nav_item(&document, "Pinned").contains("aria-current"));
    let body = document["body"].as_str().expect("document");
    assert!(!body.contains("Pinned notes"));
    assert!(body.contains("Ship the offline editor"));
    tilolang_web::app_close(page);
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
    let canvas = body
        .split_once(r#"class="w-map canvas ground""#)
        .expect("canvas")
        .1;
    let key = canvas
        .split_once("data-k=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    assert_eq!(body.matches("w-map canvas").count(), 1);
    let (workspace, shortcuts) = body
        .split_once(r#"aria-label="Dock""#)
        .expect("the canvas keeps its dock");
    assert!(workspace.contains(r#"data-at="bottom""#));
    assert!(shortcuts.contains(r#"aria-label="Launcher""#));
    assert!(body.contains("Ship the offline editor, then sharing."));
    let placed = body.matches("w-map-pin canvas-pin").count();
    assert!(
        placed >= 7,
        "six notes and a terminal each stand at their point on the canvas, {placed} do: {body}"
    );
    // The terminal has no resource the shell can draw: its window's well names its place,
    // for the page's host to fill.
    assert!(body.contains("data-well=\"c-terminal\""), "{body}");
    let source = body
        .split_once("data-carries=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let cmd = serde_json::json!({"kind":"fire","key":key,"event":"drop","source":source,"value":[795,796]});
    let moved: Json =
        serde_json::from_str(&tilolang_web::web_act(handle(&answer), &cmd.to_string())).unwrap();
    assert_eq!(moved["pressed"][0]["action"], "position");
    assert_eq!(
        moved["pressed"][0]["argument"],
        serde_json::json!({"x":792,"y":792})
    );
    for (event, value) in [("seen", [0, 0, 1280, 800]), ("frame", [112, 94, 440, 300])] {
        let cmd = serde_json::json!({"kind":"fire","key":key,"event":event,"value":value});
        let result: serde_json::Value =
            serde_json::from_str(&tilolang_web::web_act(handle(&answer), &cmd.to_string()))
                .unwrap();
        assert_eq!(result["ok"], true, "{}", result["message"]);
        if event == "frame" {
            let html = result["body"].as_str().unwrap();
            assert!(
                html.contains("Ask or find anything") && html.contains("c-terminal"),
                "{html}"
            );
        }
    }
    tilolang_web::app_close(handle(&answer));
}

#[test]
fn startup_packages_survive_a_failed_load_and_yield_to_source_edits() {
    use tilolang_web::files::{build_startup_package, merge_startup_packages};

    let root = "apps/tl/counter";
    let path = "apps/tl/counter/app.tl";
    let source = app_files().remove(path).expect("counter source");
    let files = serde_json::json!({path: source});
    let mut bundle: Json = serde_json::from_str(&build_startup_package(&files.to_string(), root))
        .expect("build result");
    assert_eq!(bundle["ok"], true, "{}", bundle["message"]);
    bundle["files"] = files;
    let install = |bundle: &Json| {
        serde_json::from_str::<Json>(&merge_startup_packages(&bundle.to_string()))
            .expect("load result")["ok"]
            == true
    };
    bundle["roots"] = serde_json::json!({"apps/tl/shell": [root]});
    assert!(!install(&bundle));
    bundle["roots"] = serde_json::json!({root: [root]});
    assert!(install(&bundle));
    bundle["modules"][0]["wasm"] = "invalid".into();
    bundle["files"][path] = "not a package".into();
    assert!(!install(&bundle));
    let first = open("", root, r#"{"scenario":""}"#);
    assert_eq!(first["ok"], true, "{}", first["message"]);
    tilolang_web::app_close(handle(&first));

    let edit = serde_json::json!({path: source.replace(r#""Count""#, r#""New total""#)});
    tilolang_web::merge_files(&edit.to_string());
    let next = open("", root, r#"{"scenario":""}"#);
    assert!(
        next["body"]
            .as_str()
            .is_some_and(|html| html.contains("New total"))
    );
    tilolang_web::app_close(handle(&next));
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
        ("apps/tl/files", "Field notes.txt"),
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

#[test]
fn note_style_choices_keep_marks_and_offer_the_selected_paragraph() {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.encode("# Plan\n\n**First**\n\nSecond");
    let options = serde_json::json!({"scenario":"", "open":{"name":"plan.md", "bytes":bytes}});
    let answer = open(
        &files_json(&app_files()),
        "apps/tl/notes",
        &options.to_string(),
    );
    let page = handle(&answer);
    let body = answer["body"].as_str().expect("a note");
    assert!(body.contains("<strong>First</strong>"));
    // A fallback to plain editing must retain the size of the styled note.
    let type_style = |host: &str| {
        body.split('<')
            .find(|tag| tag.contains(&format!(r#"class="{host}""#)))
            .expect("note editing host")
            .split_once('>')
            .unwrap()
            .0
            .split_once("style=\"")
            .expect("the note sets a body size")
            .1
            .split_once('"')
            .unwrap()
            .0
    };
    assert_eq!(type_style("w-block-editor"), type_style("w-block-prose"));
    let editor = body
        .split_once(r#"<textarea class="w-block-editor""#)
        .expect("body editor")
        .1
        .split_once('>')
        .expect("open tag")
        .0;
    let attr = |name: &str| {
        editor
            .split_once(&format!("{name}=\""))
            .expect("attribute")
            .1
            .split_once('"')
            .expect("value")
            .0
    };
    let field = attr("data-field");
    let record = attr("data-record");
    let choose = |body: &str, choice: &str, before: &str| {
        let key = body
            .split('<')
            .find(|tag| {
                tag.contains(r#"aria-label="Text style""#) && tag.contains("data-menu-toggle")
            })
            .unwrap()
            .split_once(r#"data-menu-toggle=""#)
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let act = |cmd: Json| {
            serde_json::from_str::<Json>(&tilolang_web::web_act(page, &cmd.to_string())).unwrap()
        };
        let opened = act(serde_json::json!({"kind":"menu_toggle","key":key}));
        let item = opened["body"]
            .as_str()
            .unwrap()
            .split("<button ")
            .filter_map(|s| s.split_once("</button>"))
            .find(|(tag, _)| tag.contains(&format!(">{choice}<")))
            .unwrap()
            .0;
        let item_key = item
            .split_once(r#"data-k=""#)
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        act(
            serde_json::json!({"kind":"fire","key":item_key,"event":"choose",
            "paragraph":{"key":attr("data-k"),"record":record,"field":field,"before":before,"place":0}}),
        )
    };
    let result = choose(body, "Heading 1", "First");
    assert_eq!(
        result["pressed"],
        serde_json::json!([{"resource":record,"action":"edit-block",
        "argument":{"block":format!("{field}.0"),"before":"First","text":"First","heading":1}}]),
        "{}",
        result["message"]
    );
    let styled = result["body"].as_str().unwrap();
    assert!(styled.contains(r#"aria-level="1""#) && styled.contains("<strong>First</strong>"));
    let reset = choose(styled, "Body text", "First");
    assert_eq!(reset["pressed"][0]["argument"]["heading"], 0);
    let original = reset["body"].as_str().unwrap();
    assert!(original.contains("<strong>First</strong>"));
    assert_eq!(choose(original, "Heading 2", "Old")["ok"], false);
    tilolang_web::app_close(page);
}

#[test]
fn typing_in_a_note_offers_only_the_edited_paragraph_of_its_bound_body() {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.encode("# Plan\n\n**First**\n\nSecond");
    let options = serde_json::json!({"scenario":"", "open":{"name":"plan.md", "bytes":bytes}});
    let answer = open(
        &files_json(&app_files()),
        "apps/tl/notes",
        &options.to_string(),
    );
    let page = handle(&answer);
    let body = answer["body"].as_str().expect("a note");
    assert!(body.contains("<strong>First</strong>"));
    let editor = body
        .split_once(r#"<textarea class="w-block-editor""#)
        .expect("body editor")
        .1
        .split_once('>')
        .expect("open tag")
        .0;
    let attr = |name: &str| {
        editor
            .split_once(&format!("{name}=\""))
            .expect("attribute")
            .1
            .split_once('"')
            .expect("value")
            .0
    };
    let field = attr("data-field");
    let record = attr("data-record");
    let edit = |record: &str, before: &str, text: &str| {
        let cmd = serde_json::json!({"kind":"edit", "key":attr("data-k"), "text":text,
            "note":{"record":record, "field":field, "before":before}});
        serde_json::from_str::<Json>(&tilolang_web::web_act(page, &cmd.to_string())).expect("edit")
    };
    let stale = edit(
        "tl:so.tilo.notes:root-other/other",
        "First\nSecond",
        "First!\nSecond",
    );
    assert_eq!(stale["ok"], false);
    let result = edit(record, "First\nSecond", "First!\nSecond");
    assert_eq!(result["ok"], true, "{}", result["message"]);
    assert_eq!(
        result["pressed"],
        serde_json::json!([{
            "resource":record, "action":"edit-block",
            "argument":{"block":format!("{field}.0"),"text":"First!", "before":"First"}
        }])
    );
    let result = edit(record, "First!\nSecond", "First!\nSecond!");
    assert_eq!(result["pressed"][0]["argument"]["text"], "Second!");
    assert_eq!(
        result["pressed"][0]["argument"]["block"],
        format!("{field}.1")
    );
    let result = edit(record, "First!\nSecond!", "A First!\nSecond!");
    assert_eq!(result["pressed"][0]["argument"]["text"], "A First!");
    let result = edit(record, "A First!\nSecond!", "A fine First!\nSecond!");
    assert_eq!(result["pressed"][0]["argument"]["text"], "A fine First!");
    let split = edit(record, "A fine First!\nSecond!", "A fine Fi\nrst!\nSecond!");
    assert_eq!(split["pressed"][0]["argument"]["text"], "A fine Fi\nrst!");
    let join = edit(record, "A fine Fi\nrst!\nSecond!", "A fine First!\nSecond!");
    assert_eq!(join["pressed"][0]["argument"]["before"], "A fine Fi\nrst!");
    tilolang_web::app_close(page);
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
    let select = |res: &Json, label: &str| {
        let body = res["body"].as_str().unwrap();
        let button = body
            .split_once(&format!(">{label}</span>"))
            .unwrap()
            .0
            .rsplit_once("<button ")
            .unwrap()
            .1
            .split('>')
            .next()
            .unwrap();
        fire(h, button)
    };
    let themes = select(&set_cat, "Themes");
    let first = themes["body"].as_str().unwrap();
    assert!(first.contains("Installed theme packages"), "{first}");
    let shell = select(&themes, "Shell");
    let second = shell["body"].as_str().unwrap();
    assert!(
        !second.contains("Installed theme packages")
            && second.contains("w-nav-content")
            && second != first,
        "{second}"
    );
    let models = select(&shell, "Agent models");
    let third = models["body"].as_str().unwrap();
    assert!(
        third.contains("ChatGPT") || third.contains("API key") || third.contains("Providers"),
        "{third}"
    );
    assert!(tilolang_web::app_close(h));
}

fn assistant_models(h: u32, configured: bool) -> String {
    let reading = serde_json::json!({"providers": [{
            "id":"test","name":"Test","enabled":true,"configured":configured,
            "protocol":"open-ai-compatible","endpoint":"http://127.0.0.1:1/v1",
            "signs_in":false,"models":[],"default_model":"test-model",
            "account":null,"reasoning":null,"headers":[],
        }],"defaultProvider":null,"assignments":[],"presets":[],"local":null});
    let update: Json = serde_json::from_str(&tilolang_web::web_set_reading(
        h,
        "models",
        &reading.to_string(),
    ))
    .expect("model update");
    update
        .get("body")
        .and_then(Json::as_str)
        .expect("setup step")
        .to_owned()
}

#[test]
fn assistant_surfaces_questions_before_busy_jobs_and_pages_older_results() {
    use serde_json::json;
    let files = files_json(&app_files());
    let app = open(
        &files,
        "apps/tl/assistant",
        r#"{"viewerId":"ada","viewerName":"Ada","width":390,"height":720}"#,
    );
    let h = handle(&app);
    let supply = |key, reading: Json| {
        let answer: Json =
            serde_json::from_str(&tilolang_web::web_set_reading(h, key, &reading.to_string()))
                .expect("reading");
        assert_eq!(answer.get("ok"), Some(&Json::Bool(true)), "{answer}");
    };
    supply(
        "workspace/members",
        json!({"people":[
            {"actor":{"member":{"person":"ada"}},"name":"Ada"},
            {"actor":{"member":{"agent":{"id":"assistant","person":"ada"}}},"name":"Assistant"},
            {"actor":{"member":{"agent":{"id":"a14","person":"ada"}}},"name":"Sam"}
        ]}),
    );
    let mut agents = vec![
        json!({"id":"assistant","name":"Assistant","acts_for":"ada","state":"active","created_at":1}),
    ];
    let mut job = |title: &str, status: &str, line: &str| {
        let time = agents.len() + 1;
        agents.push(json!({"id":format!("a{time}"),"name":"Sam","acts_for":"ada","state":"active","created_at":time,
            "sub":{"started_by":"assistant","job":title,"stands":status,"since":time,"line":line,"role":"Reviewer","kind":"subtask","depth":1,"notes":[],"produced":[]}}));
    };
    for i in 0..10 {
        job(&format!("Review chapter {i}"), "done", "No changes");
    }
    job("Check links", "failed", "Source unavailable");
    job("Compare layouts", "stopped", "Stopped by Ada");
    job("Share the plan", "needs_person", "Include guests?");
    job("Read the notes", "working", "Checking screenshots");
    // The busy job belongs to a finished parent. Keep that path while
    // the other finished jobs live in the paged history.
    let child = agents.last_mut().unwrap();
    child["sub"]["started_by"] = json!("a2");
    child["sub"]["depth"] = json!(2);
    supply("workspace:tilo.workspace.agent", json!({"agents":agents}));
    let home = assistant_models(h, true);
    assert!(home.contains("Sam · Include guests?"));
    assert!(!home.contains("Review chapter 1<"));
    let question = home.find("Share the plan").expect("pending job");
    let parent = home.find("Review chapter 0").expect("branch parent");
    let busy = home.find("Read the notes").expect("child job");
    assert!(question < parent && parent < busy);
    let nav = home
        .split_once(r#"data-nav-key="/sub-agents""#)
        .expect("sub-agents")
        .1;
    let opened = fire(h, nav.split_once('>').expect("nav button").0);
    let body = opened.get("body").and_then(Json::as_str).expect("jobs");
    let returned = cancel_job_from_menu_and_page(h, body);
    let body = returned["body"].as_str().expect("back to jobs");
    let (_, cards) = body
        .split_once("Include guests?")
        .expect("question visible");
    let (_, history) = cards
        .split_once("Checking screenshots")
        .expect("active job follows question");
    assert!(history.contains(">Stopped<") && history.contains(">Failed<"));
    assert!(!history.contains("Review chapter 0"));
    let more = history
        .split_once("Show older jobs")
        .expect("more results")
        .0
        .rsplit_once("<button")
        .expect("show more button")
        .1;
    let expanded = fire(h, more);
    let page = expanded
        .get("body")
        .and_then(Json::as_str)
        .expect("expanded jobs");
    assert!(
        page.split_once("Include guests?")
            .expect("question remains visible")
            .1
            .contains("Review chapter 0")
    );
    answer_pending_job(h, page);
    assert!(tilolang_web::web_close_app(h));
}

fn cancel_job_from_menu_and_page(h: u32, body: &str) -> Json {
    use serde_json::json;
    // Cancelling the multiline job editor must return to the live list
    // without starting work or losing the question that needs an answer.
    let open_and_cancel = |button: &str| {
        let starting = fire(h, button);
        let job_field = starting
            .get("body")
            .expect("job page")
            .as_str()
            .expect("job form")
            .split('<')
            .find(|tag| tag.starts_with("textarea ") && tag.contains("Describe the task"))
            .expect("job field");
        assert!(job_field.contains("data-field-cancel"));
        let cancel = json!({"kind":"fire","event":"cancel","key":button_attr(job_field, "data-k")});
        let returned: Json = serde_json::from_str(&tilolang_web::web_act(h, &cancel.to_string()))
            .expect("cancel job");
        assert!(
            returned
                .get("pressed")
                .and_then(Json::as_array)
                .expect("actions")
                .is_empty()
        );
        returned
    };
    let menu = button_with_label(body, "Ctrl+Shift+N");
    let restored = open_and_cancel(menu);
    let jobs = restored
        .get("body")
        .and_then(Json::as_str)
        .expect("job list");
    let primary = jobs
        .split("<button ")
        .filter_map(|part| part.split_once("</button>"))
        .find(|(tag, _)| tag.contains("w-btn primary") && tag.contains(">Start a sub-agent<"))
        .expect("start from the page")
        .0;
    open_and_cancel(primary)
}

// Answer on the card, leave midway, then resume the same private
// draft from the conversation and send it back on the card.
fn answer_pending_job(h: u32, page: &str) {
    let press = |body: &str, needle| {
        fire(h, button_with_label(body, needle))
            .get("body")
            .and_then(Json::as_str)
            .expect("updated jobs")
            .to_owned()
    };
    let writing = press(page, ">Reply<");
    let editor = writing
        .split_once("Include guests?")
        .expect("question")
        .1
        .split_once("<textarea ")
        .expect("quick reply")
        .1
        .split_once('>')
        .expect("end of field tag")
        .0;
    let key = editor
        .split_once("data-k=\"")
        .expect("reply key")
        .1
        .split_once('"')
        .expect("end of key")
        .0;
    let edit = serde_json::json!({"kind":"edit","key":key,"text":"Invited guests only."});
    let edited: Json =
        serde_json::from_str(&tilolang_web::web_act(h, &edit.to_string())).expect("edit response");
    let closed = press(
        edited
            .get("body")
            .and_then(Json::as_str)
            .expect("edited reply"),
        r#"aria-label="Close reply""#,
    );
    let direct = press(&closed, r#"data-nav-key="/sub/a14""#);
    assert!(direct.contains(">Invited guests only.</textarea>"));
    let jobs = press(&direct, r#"data-nav-key="/sub-agents""#);
    let resumed = press(&jobs, ">Reply<");
    assert!(resumed.contains(">Invited guests only.</textarea>"));
    let control = button_with_label(&resumed, r#"aria-label="Send""#);
    assert!(control.contains(r#"data-send-to="tl:so.tilo.chat:"#));
    let sent = press(&resumed, r#"aria-label="Send""#);
    assert!(sent.contains("Reply sent"));
    let posted = press(&sent, r#"data-nav-key="/sub/a14""#);
    assert_eq!(posted.matches("Invited guests only.").count(), 1);
    assert!(!posted.contains(">Invited guests only.</textarea>"));
}

#[test]
fn assistant_model_choice_keeps_the_provider_mark_from_trigger_to_picker() {
    let app = open(
        &files_json(&app_files()),
        "apps/tl/assistant",
        r#"{"scenario":"a connected assistant","viewerId":"ada","viewerName":"Ada","width":390,"height":844}"#,
    );
    let h = handle(&app);
    let body = app["body"].as_str().expect("connected assistant");
    let trigger = button_with_label(body, ">Claude Sonnet 4<");
    let ink = trigger
        .split_once("--provider-ink:")
        .expect("provider colour")
        .1
        .split('"')
        .next()
        .unwrap();
    assert!(!ink.is_empty());
    let key = trigger
        .split_once(r#"data-k=""#)
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let cmd = serde_json::json!({"kind":"menu_toggle","key":key});
    let opened: Json =
        serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("picker");
    let picker = opened["body"]
        .as_str()
        .expect("open picker")
        .split_once("w-popover-body")
        .unwrap()
        .1;
    assert!(picker.contains(">Claude<") && picker.contains(ink));
    assert!(!picker.contains(">sonnet<"));
    assert!(picker.contains("200k tokens · Vision"));
    assert!(picker.contains("Refresh models"));
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn assistant_setup_has_one_window_header_and_one_set_of_commands() {
    let files = files_json(&app_files());
    let assistant = open(&files, "apps/tl/assistant", r#"{"width":390,"height":720}"#);
    assert_eq!(assistant["ok"], true, "{}", assistant["message"]);
    let html = assistant["body"].as_str().expect("setup page");
    assert_eq!(html.matches(r#"<header class="w-nav-head">"#).count(), 1);
    assert_eq!(html.matches(r#"class="w-overflow-menu""#).count(), 1);
    let h = handle(&assistant);
    assert!(html.contains("Ask anything") && !html.contains("GitHub Copilot"));
    let choose = button_with_label(html, ">Choose a model<");
    let picker = fire(h, choose);
    let html = picker["body"].as_str().expect("model dialog");
    assert!(html.contains("Connect a model"));
    for (name, method) in [
        ("ChatGPT", "Sign in"),
        ("GitHub Copilot", "Sign in"),
        ("Claude", "API key"),
        ("Gemini", "API key"),
    ] {
        let (before, after) = html.split_once(&format!(">{name}<")).expect("provider");
        let row = before.rsplit_once("class=\"w-list-row").expect("row").1;
        assert!(row.contains(r#"data-ev="activate""#));
        assert!(row.contains(r#"role="button""#));
        assert!(row.contains(r#"tabindex="0""#));
        let choice = after.split_once("w-row-chevron").expect("next step").0;
        assert!(choice.contains(&format!(">{method}</span>")));
    }
    let key = assistant_models(h, false);
    assert!(key.contains("Your Test API key") && key.contains(r#"type="password""#));
    let ready = assistant_models(h, true);
    assert!(ready.contains("Start chat") && !ready.contains("Connect a model"));
    let settings = button_with_label(&ready, ">test-model<");
    let answer = fire(h, settings);
    let call = &answer["pressed"][0];
    assert_eq!(
        call["argument"]["link"], "settings://agent_models",
        "{call}"
    );
    assert!(tilolang_web::web_close_app(handle(&assistant)));
}

#[test]
fn tasks_today_can_complete_and_schedule_inbox_items_without_opening_detail() {
    let home = open(
        &files_json(&app_files()),
        "apps/tl/tasks",
        r#"{"scenario":"an open inbox","width":320,"height":568}"#,
    );
    let h = handle(&home);
    let body = home["body"].as_str().unwrap();
    let check = body
        .split("<input ")
        .find(|tag| {
            let attrs = tag.split('>').next().unwrap();
            attrs.contains(r#"aria-label="Pick up the prints""#)
                && attrs.contains(r#"data-ev="check""#)
        })
        .unwrap();
    let checked = fire(h, check);
    let preview = checked["body"].as_str().unwrap();
    assert!(!preview.contains("Pick up the prints"));
    assert!(preview.contains("Return the library books"));
    let planned = fire(h, button_with_label(preview, "Make this task due today"));
    let today = planned["body"].as_str().unwrap();
    assert!(!today.contains("Nothing planned for today"));
    assert!(today.contains("w-vlist") && today.contains("Return the library books"));
    assert!(!today.contains("w-list-back"));
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn tasks_opens_the_latest_undated_task_directly_from_today() {
    let first = open(
        &files_json(&app_files()),
        "apps/tl/tasks",
        r#"{"scenario":"an open inbox","width":320,"height":568}"#,
    );
    let h = handle(&first);
    let today = first["body"].as_str().expect("tasks home");
    let row = today
        .split_once("class=\"w-list-row interactive\"")
        .expect("an inbox preview")
        .1
        .split_once('>')
        .expect("row attributes")
        .0;
    let opened = fire(h, row);
    let detail = opened["body"].as_str().expect("task detail");
    assert!(detail.contains(">Pick up the prints</textarea>"));
    assert!(detail.contains("w-list-back"));
    assert!(tilolang_web::web_close_app(h));
}

mod task_detail_input {
    use super::*;
    use serde_json::json;

    fn detail() -> (u32, String) {
        localized_detail("en-US")
    }

    fn localized_detail(locale: &str) -> (u32, String) {
        let home = open(
            &files_json(&app_files()),
            "apps/tl/tasks",
            &json!({"scenario":"an open inbox","width":1440,"height":900,"locale":locale})
                .to_string(),
        );
        let h = handle(&home);
        let row = home
            .get("body")
            .expect("home")
            .as_str()
            .expect("Tasks home")
            .split_once("class=\"w-list-row interactive\"")
            .expect("recent task")
            .1
            .split_once('>')
            .expect("row attributes")
            .0;
        let opened = fire(h, row);
        let body = opened
            .get("body")
            .expect("detail")
            .as_str()
            .expect("detail page");
        assert!(body.contains("Pick up the prints"));
        (h, body.to_owned())
    }

    fn control<'a>(body: &'a str, placeholder: &str) -> &'a str {
        body.split("<textarea ")
            .skip(1)
            .filter_map(|s| s.split_once('>').map(|v| v.0))
            .find(|tag| tag.contains(&format!("placeholder=\"{placeholder}\"")))
            .expect("bound detail control")
    }

    fn attr<'a>(tag: &'a str, name: &str) -> &'a str {
        tag.split_once(&format!("{name}=\""))
            .expect("bound attribute")
            .1
            .split_once('"')
            .expect("attribute close")
            .0
    }

    fn edit(h: u32, tag: &str, text: &str) -> Json {
        let cmd = json!({"kind":"edit", "key":attr(tag, "data-k"), "text":text, "mode":"edit"});
        let out = command(h, &cmd);
        assert_eq!(out.get("ok"), Some(&Json::Bool(true)), "edit failed");
        out
    }

    #[test]
    fn project_board_places_live_tasks_and_ignores_stale_slots() {
        let home = open(
            &files_json(&app_files()),
            "apps/tl/tasks",
            r#"{"scenario":"a project board","width":1160,"height":670}"#,
        );
        let h = handle(&home);
        let project = home["body"]
            .as_str()
            .expect("project")
            .rsplit_once("<main ")
            .unwrap()
            .1;
        let board = fire(h, button_with_label(project, ">Board<"));
        let body = board["body"].as_str().expect("board");
        let key = attr(body.split_once(r#"class="w-board""#).unwrap().1, "data-k");
        let columns = |s: &str| -> Vec<String> {
            s.split(r#"<section class="w-board-col""#)
                .skip(1)
                .map(|c| c.split_once("</section>").unwrap().0.to_owned())
                .collect()
        };
        let cards = |column: &str| -> Vec<String> {
            column
                .split(r#"class="w-list-item w-board-card""#)
                .skip(1)
                .map(|c| attr(c, "data-k").to_owned())
                .collect()
        };
        let start = columns(body);
        let moved = &cards(&start[0])[0];
        let todo = attr(&start[1], "data-k");
        let place = |source: &str, slot: &str| {
            let result = command(
                h,
                &json!({"kind":"fire","event":"drop","board":key,
                "key":todo,"source":source,"slot":slot}),
            );
            assert_eq!(result["ok"], true);
            columns(result["body"].as_str().unwrap())
        };
        // The slot belongs to another column. Do not silently append.
        assert_eq!(place(moved, &cards(&start[2])[0]), start);
        let after = place(moved, &cards(&start[1])[1]);
        let title = "Measure the new bedroom";
        assert!(!after[0].contains(title));
        let position = |column: &str, label: &str| column.find(label).expect("task");
        assert!(position(&after[1], "Book the van") < position(&after[1], title));
        assert!(position(&after[1], title) < position(&after[1], "Give notice"));
        let end = place(&cards(&after[1])[0], "");
        assert!(position(&end[1], "Give notice") < position(&end[1], "Book the van"));
        assert!(tilolang_web::web_close_app(h));
    }

    #[test]
    fn upcoming_board_quick_entry_in_both_layouts() {
        let files = files_json(&app_files());
        for width in [390, 1440] {
            let home = open(
                &files,
                "apps/tl/tasks",
                &json!({"width":width, "height":900}).to_string(),
            );
            let h = handle(&home);
            let views = home["body"].as_str().expect("Tasks");
            let board = fire(h, button_with_label(views, ">Board<"));
            let board = board["body"].as_str().expect("Board");
            let upcoming = fire(h, button_with_label(board, ">Upcoming<"));
            let body = upcoming["body"].as_str().expect("Upcoming");
            assert!(
                upcoming["pressed"]
                    .as_array()
                    .expect("navigation")
                    .is_empty()
            );
            let primary = button_with_label(body, "New task");
            assert!(primary.contains("primary") && primary.contains(r#"data-ev="press""#));
            let target = attr(primary, "data-entry-key");
            let backlog = body
                .split_once("w-board-col-head")
                .expect("first column")
                .1
                .split_once("</section>")
                .expect("first column end")
                .0;
            assert!(backlog.contains(">Backlog<"));
            let field = backlog
                .split("<input ")
                .skip(1)
                .find(|tag| tag.contains("data-entry-cancel"))
                .expect("quick entry");
            let key = attr(field, "data-k");
            assert_eq!(target, format!("root:{key}"));
            assert_eq!(
                body.matches(&format!(r#"data-entry-key="{target}""#))
                    .count(),
                2
            );
            assert!(body.matches("data-entry-cancel").count() > 1);
            assert_eq!(attr(field, "data-a"), "edit");
            assert_eq!(attr(field, "data-submit"), "1");
            assert_eq!(attr(field, "type"), "text");
            let draft = edit(h, field, "Tentative rehearsal");
            assert!(draft["pressed"].as_array().expect("draft").is_empty());
            let cancelled = command(h, &json!({"kind":"fire","event":"cancel","key":key}));
            assert_eq!(cancelled["ok"], true);
            assert!(cancelled["pressed"].as_array().expect("cancel").is_empty());
            assert!(
                !cancelled["body"]
                    .as_str()
                    .expect("cancelled")
                    .contains("Tentative rehearsal")
            );
            let title = "Collect boxes";
            edit(h, field, title);
            let sent = command(
                h,
                &json!({"kind":"fire","event":"submit","key":key,"value":title}),
            );
            assert_eq!(sent["ok"], true);
            let calls = sent["pressed"].as_array().expect("actions");
            assert_eq!(calls.len(), 1);
            let call = calls.first().expect("new task");
            assert_eq!(call["action"], "new_task");
            assert_eq!(call["argument"]["title"], title);
            assert_eq!(call["argument"]["status"], "backlog");
            assert!(call["argument"]["due"].is_null());
            assert!(tilolang_web::web_close_app(h));
        }
    }

    #[test]
    fn due_date_uses_the_field_translation() {
        let (h, body) = localized_detail("de-DE");
        let date = body
            .split("<input ")
            .skip(1)
            .filter_map(|s| s.split_once('>').map(|v| v.0))
            .find(|tag| tag.contains(r#"type="date""#))
            .expect("due date");
        assert_eq!(attr(date, "aria-label"), "Fällig");
        assert_eq!(attr(date, "data-a"), "edit");
        assert!(tilolang_web::web_close_app(h));
    }

    #[test]
    fn a_trailing_lead_in_quick_entry_waits_for_submission() {
        let page = open(
            &files_json(&app_files()),
            "apps/tl/tasks",
            r#"{"width":1360,"height":830,"locale":"de-DE"}"#,
        );
        let h = handle(&page);
        let field = drawn(&page)
            .split("<input ")
            .skip(1)
            .filter_map(|s| s.split_once('>').map(|v| v.0))
            .find(|tag| tag.contains("data-entry-cancel") && tag.contains("data-submit"))
            .expect("Tasks quick entry");
        let title = "Öl am Ufer";
        for (i, ch) in title.char_indices() {
            let prefix = title.get(..i + ch.len_utf8()).expect("character boundary");
            let draft = edit(h, field, prefix);
            assert_eq!(draft["pressed"], json!([]));
        }
        for text in ["Öl am ", "Öl am", title] {
            assert_eq!(edit(h, field, text)["pressed"], json!([]));
        }
        let created = command(
            h,
            &json!({"kind":"fire","event":"submit","key":attr(field,"data-k"),"value":title}),
        );
        let calls = created["pressed"].as_array().expect("task creation");
        assert_eq!(calls.len(), 1);
        let call = calls.first().expect("new task");
        assert_eq!(call["action"], "new_task");
        assert_eq!(call["argument"]["title"], title);
        assert!(tilolang_web::web_close_app(h));
    }

    #[test]
    fn a_completed_due_date_edits_only_the_open_task() {
        let (h, body) = detail();
        let task = attr(control(&body, "Enter task title"), "data-record");
        let date = body
            .split("<input ")
            .skip(1)
            .filter_map(|s| s.split_once('>').map(|v| v.0))
            .find(|tag| tag.contains(r#"type="date""#))
            .expect("due date");
        assert_eq!(attr(date, "aria-label"), "Due");
        assert_eq!(attr(date, "data-a"), "edit");
        let out = edit(h, date, "2026-12-26");
        assert_eq!(out["pressed"].as_array().expect("calls").len(), 1);
        let call = &out["pressed"][0];
        assert_eq!(call["resource"], task);
        assert_eq!(call["action"], "edit-text");
        assert_eq!(
            call["argument"],
            json!({"field":"g6kykjp2","value":"2026-12-26"})
        );
        assert!(tilolang_web::web_close_app(h));
    }

    fn priority(body: &str) -> &str {
        body.split("<select ")
            .skip(1)
            .filter_map(|s| s.split_once("</select>").map(|v| v.0))
            .find(|tag| tag.contains("aria-label=\"Priority\""))
            .expect("priority menu")
    }

    #[test]
    fn priority_uses_the_declared_name_and_status_keeps_its_action_input() {
        let (h, mut body) = detail();
        let task = attr(control(&body, "Enter task title"), "data-record").to_owned();
        for (label, name, id) in [("High", "high", "clxahlh2"), ("Low", "low", "mq2uqfpl")] {
            let menu = priority(&body);
            let option = menu
                .split_once(&format!(">{label}</option>"))
                .expect("case")
                .0
                .rsplit_once("<option ")
                .expect("option")
                .1;
            assert_eq!(attr(option, "value"), id);
            assert_eq!(attr(menu, "data-a"), "edit");
            let out = edit(h, menu, id);
            assert_eq!(out["pressed"].as_array().unwrap().len(), 1);
            let call = &out["pressed"][0];
            assert_eq!(call["resource"], task);
            assert_eq!(call["action"], "edit-text");
            assert_eq!(call["argument"], json!({"field":"4sriymst","value":name}));
            body = out["body"].as_str().expect("after selection").to_owned();
            assert!(priority(&body).contains(&format!("selected>{label}</option>")));
        }
        let named = edit(h, priority(&body), "medium");
        assert_eq!(
            named["pressed"][0]["argument"],
            json!({"field":"4sriymst","value":"medium"})
        );
        let shown = named["body"].as_str().unwrap();
        assert!(priority(shown).contains("selected>Medium</option>"));
        let title = edit(h, control(shown, "Enter task title"), "mq2uqfpl");
        assert_eq!(
            title["pressed"][0]["argument"],
            json!({"field":"oidkt4g5","value":"mq2uqfpl"})
        );
        let moved = todo(h, title["body"].as_str().unwrap());
        assert_eq!(
            moved["pressed"][0]["argument"],
            json!({"field":"2xssorsk","value":"ecladcck"})
        );
        assert!(tilolang_web::web_close_app(h));
    }

    #[test]
    fn an_unknown_selection_never_produces_an_edit() {
        let (h, body) = detail();
        let chosen = edit(h, priority(&body), "clxahlh2");
        let before = chosen["body"].as_str().expect("after selection");
        assert!(priority(before).contains("selected>High</option>"));
        let key = attr(priority(before), "data-k");
        for invalid in ["not-a-priority", "ecladcck"] {
            let refused = command(
                h,
                &json!({"kind":"edit","mode":"edit","key":key,"text":invalid}),
            );
            assert_eq!(refused["pressed"], json!([]));
            let shown = refused["body"].as_str().expect("refused edit");
            assert!(shown.contains("w-notice") && shown.contains(invalid));
            assert!(priority(shown).contains("selected>High</option>"));
        }
        let recovery = edit(h, priority(before), "low");
        assert_eq!(
            recovery["pressed"][0]["argument"],
            json!({"field":"4sriymst","value":"low"})
        );
        assert!(tilolang_web::web_close_app(h));
    }

    #[test]
    fn title_keeps_every_suffix_for_the_same_task() {
        let (h, mut body) = detail();
        let initial = control(&body, "Enter task title");
        assert!(initial.contains("data-single-line"));
        let resource = attr(initial, "data-record").to_owned();
        let field = attr(initial, "data-field").to_owned();
        assert_eq!(field, "oidkt4g5");
        let mut typed = String::new();
        for ch in "Check the Aster shelter".chars() {
            typed.push(ch);
            let out = edit(h, control(&body, "Enter task title"), &typed);
            body = out["body"].as_str().expect("render").to_owned();
            assert!(body.contains(&format!(">{typed}</textarea>")));
            let calls = out["pressed"].as_array().expect("outgoing actions");
            assert_eq!(calls.len(), 1, "one title action at {typed}");
            let call = calls.first().expect("title edit");
            assert_eq!(call["resource"], resource);
            assert_eq!(call["action"], "edit-text");
            assert_eq!(call["argument"], json!({"field":field,"value":typed}));
        }
        assert!(tilolang_web::web_close_app(h));
    }

    fn command(h: u32, cmd: &Json) -> Json {
        serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("reply")
    }

    fn paragraph(tag: &str, before: &str, text: &str) -> Json {
        json!({"kind":"edit", "key":attr(tag,"data-k"), "mode":"edit", "text":text,
            "note":{"record":attr(tag,"data-record"),"field":attr(tag,"data-field"),"before":before}})
    }

    fn todo(h: u32, body: &str) -> Json {
        let select = body
            .split("<select ")
            .skip(1)
            .filter_map(|s| s.split_once("</select>").map(|v| v.0))
            .find(|tag| tag.contains("aria-label=\"Status\""))
            .expect("status");
        assert!(select.contains("selected>Backlog</option>"));
        let option = select
            .split_once(">To do</option>")
            .expect("To do")
            .0
            .rsplit_once("<option ")
            .expect("option")
            .1;
        edit(h, select, attr(option, "value"))
    }

    #[test]
    fn a_description_is_saved_before_moving_to_todo() {
        let (h, first) = detail();
        let title = control(&first, "Enter task title");
        let resource = attr(title, "data-record");
        let titled = edit(h, title, "Check the Aster shelter");
        let notes = control(titled["body"].as_str().expect("detail"), "Add notes");
        let text = "Check trail markers.";
        assert_eq!(attr(notes, "data-field"), "ftjnco6i");
        let written = command(h, &paragraph(notes, "", text));
        let shown = written["body"].as_str().expect("detail");
        assert!(shown.contains(text));
        let moved = todo(h, shown);
        let shown = moved["body"].as_str().expect("To do");
        assert!(shown.contains("selected>To do</option>"));
        assert!(shown.contains(">Check the Aster shelter</textarea>"));
        assert!(shown.contains(text));
        let call = &moved["pressed"][0];
        assert_eq!(call["action"], "edit-text");
        assert_eq!(
            call["argument"],
            json!({"field":"2xssorsk","value":"ecladcck"})
        );
        assert_eq!(call["resource"], resource);
        assert_eq!(
            written["pressed"],
            json!([{"resource":resource,"action":"edit-block",
            "argument":{"block":"ftjnco6i.0","before":"","text":text}}])
        );
        assert!(tilolang_web::web_close_app(h));
    }

    #[test]
    fn a_visible_task_description_is_offered_to_its_own_record() {
        let (h, body) = detail();
        let title = control(&body, "Enter task title");
        let record = attr(title, "data-record");
        let titled = edit(h, title, "Check the Aster shelter");
        let mut body = titled["body"].as_str().expect("task detail").to_owned();
        let mut before = String::new();
        for ch in "Look for the old blue sign at the fork.".chars() {
            let notes = control(&body, "Add notes");
            assert!(notes.contains("w-block-editor"));
            let field = attr(notes, "data-field");
            let text = format!("{before}{ch}");
            let out = command(h, &paragraph(notes, &before, &text));
            assert_eq!(out["ok"], true, "{}", out["message"]);
            assert_eq!(
                out["pressed"],
                json!([{"resource":record,"action":"edit-block",
                "argument":{"block":format!("{field}.0"), "before":before, "text":text}}])
            );
            body = out["body"].as_str().expect("render").to_owned();
            assert!(body.contains(&format!(">{text}</textarea>")));
            assert!(body.contains(">Check the Aster shelter</textarea>"));
            before = text;
        }
        let notes = control(&body, "Add notes");
        let second = command(h, &paragraph(notes, &before, "Check trail markers."));
        assert_eq!(second["pressed"][0]["argument"]["before"], before);
        assert_eq!(
            second["pressed"][0]["argument"]["text"],
            "Check trail markers."
        );
        assert!(tilolang_web::web_close_app(h));
    }

    fn drawn(reply: &Json) -> &str {
        reply
            .get("body")
            .and_then(Json::as_str)
            .expect("rendered view")
    }

    fn inbox_rows() -> (u32, String, String, String) {
        let page = open(
            &files_json(&app_files()),
            "apps/tl/tasks",
            r#"{"scenario":"an open inbox","width":1440,"height":900}"#,
        );
        let h = handle(&page);
        let home = drawn(&page);
        let inbox = home
            .split_once(">Open inbox</span>")
            .expect("Inbox")
            .0
            .rsplit_once("<button")
            .expect("shortcut")
            .1;
        let list = fire(h, inbox);
        let rows = drawn(&list);
        let list_key = attr(
            rows.split_once("class=\"w-vlist\"").expect("list").1,
            "data-k",
        );
        let mut keys = rows
            .split("class=\"w-list-item\"")
            .skip(1)
            .map(|row| attr(row, "data-k"));
        let first = keys.next().expect("first row");
        let second = keys.next().expect("second row");
        (h, list_key.to_owned(), first.to_owned(), second.to_owned())
    }

    fn step_input(html: &str) -> &str {
        html.split_once("placeholder=\"Add a subtask\"")
            .expect("step entry")
            .0
            .rsplit_once("<input ")
            .expect("text field")
            .1
    }

    #[test]
    fn an_unbound_subtask_edit_cannot_reappear_under_another_task() {
        let (h, list_key, first, second) = inbox_rows();
        let mut previous = String::new();
        for (row, title, words) in [
            (&first, "Return the library books", "Count maps"),
            (&second, "Pick up the prints", "Pack frames"),
            (&first, "Return the library books", ""),
        ] {
            let opened = command(
                h,
                &json!({"kind":"fire","event":"opened","key":list_key,"row":row}),
            );
            let body = drawn(&opened);
            let parent = attr(control(body, "Enter task title"), "data-record");
            assert_ne!(parent, previous);
            previous = parent.to_owned();
            assert!(body.contains(&format!(">{title}</textarea>")));
            let step = step_input(body);
            assert_eq!(attr(step, "data-record"), parent);
            assert_eq!(attr(step, "value"), "");
            assert!(!body.contains("Count maps") && !body.contains("Pack frames"));
            if !words.is_empty() {
                let key = attr(step, "data-k");
                let reply = command(
                    h,
                    &json!({"kind":"edit","mode":"edit","key":key,"text":words}),
                );
                assert_eq!(reply["ok"], false);
                assert!(reply.get("pressed").is_none());
                assert!(reply["message"].as_str().expect("warning").contains("Copy"));
            }
            let back = command(h, &json!({"kind":"fire","event":"closed","key":list_key}));
            assert_eq!(back["pressed"], json!([]));
            let list = drawn(&back);
            assert!(
                list.contains("Return the library books") && list.contains("Pick up the prints")
            );
            assert!(!list.contains("Count maps") && !list.contains("Pack frames"));
        }
        assert!(tilolang_web::web_close_app(h));
    }

    #[test]
    fn a_new_inbox_task_cannot_inherit_a_declined_step() {
        let (h, list_key, first, _) = inbox_rows();
        let reply = command(
            h,
            &json!({"kind":"fire","event":"opened","key":list_key,"row":first}),
        );
        let body = drawn(&reply);
        let entry = step_input(body);
        let refused = command(
            h,
            &json!({"kind":"edit","mode":"edit","key":attr(entry,"data-k"),"text":"Count maps"}),
        );
        assert_eq!(refused["ok"], false);
        assert!(refused.get("pressed").is_none());
        let add = body
            .split("<input ")
            .skip(1)
            .filter_map(|s| s.split_once('>').map(|v| v.0))
            .find(|tag| tag.contains("placeholder=\"New task\"") && tag.contains("data-submit"))
            .expect("Inbox quick add");
        let typed = edit(h, add, "Collect rain jackets");
        assert_eq!(typed["pressed"], json!([]));
        let created = command(
            h,
            &json!({"kind":"fire","event":"submit","key":attr(add,"data-k"),"value":"Collect rain jackets"}),
        );
        let calls = created["pressed"].as_array().expect("standalone task");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["action"], "new_task");
        assert_eq!(calls[0]["argument"]["title"], "Collect rain jackets");
        let list = drawn(&created);
        assert!(!list.contains("Count maps"));
        let row = list
            .split("class=\"w-list-item\"")
            .skip(1)
            .find(|row| row.contains("Collect rain jackets"))
            .expect("new task in the list");
        let opened = command(
            h,
            &json!({"kind":"fire","event":"opened","key":list_key,"row":attr(row,"data-k")}),
        );
        assert_eq!(opened["pressed"], json!([]));
        let fresh = drawn(&opened);
        assert!(fresh.contains(">Collect rain jackets</textarea>"));
        let field = step_input(fresh);
        assert_ne!(attr(field, "data-record"), attr(entry, "data-record"));
        assert_eq!(attr(field, "value"), "");
        assert!(!fresh.contains("Count maps"));
        assert!(tilolang_web::web_close_app(h));
    }

    #[test]
    fn a_begun_step_still_edits_the_child_title() {
        let page = open(
            &files_json(&app_files()),
            "apps/tl/tasks",
            r#"{"scenario":"a task's subtasks","width":320,"height":660}"#,
        );
        let h = handle(&page);
        let body = drawn(&page);
        let parent = attr(control(body, "Enter task title"), "data-record");
        let entry = step_input(body);
        let key = attr(entry, "data-k");
        let start = command(
            h,
            &json!({"kind":"fire","key":key,"event":"begin","value":"C"}),
        );
        let calls = start["pressed"].as_array().expect("creation");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["action"], "add_subtask");
        assert_eq!(calls[0]["resource"], parent);
        assert_eq!(calls[0]["argument"]["title"], "C");
        let shown = drawn(&start);
        assert_eq!(
            attr(step_input(shown), "data-record"),
            parent,
            "same parent"
        );
        let next = edit(h, step_input(shown), "Count maps");
        let edits = next["pressed"].as_array().expect("bound edit");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0]["action"], "edit-text");
        assert_ne!(edits[0]["resource"], parent);
        assert_eq!(
            edits[0]["argument"],
            json!({"field":"oidkt4g5","value":"Count maps"})
        );
        let shown = drawn(&next);
        assert!(shown.contains("Write the launch post") && shown.contains("Count maps"));
        assert!(tilolang_web::web_close_app(h));
    }

    #[test]
    fn a_previous_parent_never_supplies_a_binding_for_the_next_step() {
        for via_back in [true, false] {
            let (h, list_key, first, second) = inbox_rows();
            let show = |row: &str| {
                command(
                    h,
                    &json!({"kind":"fire","event":"opened","key":list_key,"row":row}),
                )
            };
            let body = show(&first);
            let first = drawn(&body);
            let entry = step_input(first);
            let key = attr(entry, "data-k");
            let start = command(
                h,
                &json!({"kind":"fire","key":key,"event":"begin","value":"Count maps"}),
            );
            let parent = attr(control(first, "Enter task title"), "data-record");
            assert_eq!(start["pressed"].as_array().expect("begin").len(), 1);
            assert_eq!(start["pressed"][0]["resource"], parent);
            assert_eq!(start["pressed"][0]["action"], "add_subtask");
            // Editing in place must keep this entry on the same parent.
            let begun = drawn(&start);
            assert_eq!(attr(step_input(begun), "data-record"), parent);
            let next = edit(h, step_input(begun), "Count maps carefully");
            let edits = next["pressed"].as_array().expect("step edit");
            assert_eq!(edits.len(), 1);
            assert_ne!(edits[0]["resource"], parent);
            assert_eq!(edits[0]["action"], "edit-text");
            assert_eq!(
                edits[0]["argument"],
                json!({"field":"oidkt4g5","value":"Count maps carefully"})
            );
            let shown = drawn(&next);
            assert!(
                shown.contains("Return the library books")
                    && shown.contains("Count maps carefully")
            );
            if via_back {
                let back = command(h, &json!({"kind":"fire","event":"closed","key":list_key}));
                assert_eq!(back["pressed"], json!([]));
            }
            let opened = show(&second);
            let second = drawn(&opened);
            assert!(second.contains(">Pick up the prints</textarea>"));
            let field = step_input(second);
            assert_eq!(
                attr(field, "data-record"),
                attr(control(second, "Enter task title"), "data-record")
            );
            assert_eq!(attr(field, "value"), "");
            let offer = command(
                h,
                &json!({"kind":"edit","mode":"edit","key":attr(field,"data-k"),"text":"Pack frames"}),
            );
            assert_eq!(offer["ok"], false);
            assert!(offer.get("pressed").is_none());
            assert!(tilolang_web::web_close_app(h));
        }
    }

    #[test]
    fn a_stale_task_gesture_cannot_follow_the_selected_row() {
        let (h, list_key, first, second) = inbox_rows();
        let open_row = |row: &str| {
            command(
                h,
                &json!({"kind":"fire","event":"opened","key":list_key,"row":row}),
            )
        };
        let detail = open_row(&second);
        let body = detail["body"].as_str().expect("task detail");
        let notes = control(body, "Add notes");
        let record = attr(notes, "data-record");
        let mut stale = paragraph(notes, "", "Check trail markers.");
        let mut wrong = stale.clone();
        wrong["note"]["field"] = attr(control(body, "Enter task title"), "data-field").into();
        assert_eq!(command(h, &wrong)["ok"], false);
        let edited = command(h, &stale);
        assert_eq!(edited["ok"], true);
        let next = open_row(&first);
        let opened = next["body"].as_str().expect("second task");
        assert!(opened.contains(">Return the library books</textarea>"));
        let other = control(opened, "Add notes");
        assert_ne!(attr(other, "data-record"), record);
        stale["key"] = attr(other, "data-k").into();
        assert_eq!(command(h, &stale)["ok"], false);
        let clean = command(h, &paragraph(other, "", ""));
        assert_eq!(clean["ok"], true);
        assert_eq!(clean["pressed"], json!([]));
        assert!(
            !clean["body"]
                .as_str()
                .expect("second task")
                .contains("Check trail markers.")
        );
        let returned = open_row(&second);
        let shown = returned["body"].as_str().expect("original task");
        assert!(shown.contains(">Check trail markers.</textarea>"));
        assert_eq!(attr(control(shown, "Add notes"), "data-record"), record);
        assert!(tilolang_web::web_close_app(h));
    }
}

#[test]
fn tasks_opens_a_live_inbox_row_and_returns_to_the_same_list() {
    let files = files_json(&app_files());
    let first = open(
        &files,
        "apps/tl/tasks",
        r#"{"scenario":"an open inbox","width":320,"height":568}"#,
    );
    let h = handle(&first);
    let today = first["body"].as_str().expect("tasks home");
    assert!(today.contains("Nothing planned for today"));
    let button = today
        .split_once(">Open inbox</span>")
        .expect("an inbox shortcut")
        .0
        .rsplit_once("<button")
        .expect("button")
        .1;
    let list = fire(h, button);
    let body = list["body"].as_str().expect("inbox");
    let key = |prefix: &str| {
        body.split_once(prefix)
            .expect("element")
            .1
            .split_once("data-k=\"")
            .expect("key")
            .1
            .split_once('"')
            .expect("end")
            .0
    };
    let list_key = key("class=\"w-vlist\"");
    let row_key = key("class=\"w-list-item\"");
    let send = |cmd: Json| {
        let out: Json =
            serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("response");
        assert_eq!(out["ok"], true, "{}", out["message"]);
        out["body"].as_str().expect("render").to_owned()
    };
    let open_row = |row: &str| {
        send(serde_json::json!({"kind":"fire","event":"opened","key":list_key,"row":row}))
    };
    assert!(!open_row("removed-row").contains("w-list-back"));
    let detail = open_row(row_key);
    assert!(detail.contains("w-list-back") && detail.contains("data-open-item="));
    let title = detail
        .split_once(">Return the library books</textarea>")
        .expect("the opened task's editable title")
        .0
        .rsplit_once("<textarea ")
        .expect("a wrapping title control")
        .1;
    assert!(title.contains("data-single-line"));
    let title_key = title
        .split_once("data-k=\"")
        .expect("title binding")
        .1
        .split_once('"')
        .expect("end of key")
        .0;
    let edited = send(serde_json::json!({
        "kind":"edit", "key":title_key, "text":"Return books & renew card"
    }));
    assert!(edited.contains(">Return books &amp; renew card</textarea>"));
    let back = send(serde_json::json!({"kind":"fire","event":"closed","key":list_key}));
    assert!(!back.contains("w-list-back"));
    assert!(back.contains("Return books &amp; renew card") && back.contains("Pick up the prints"));
    assert!(tilolang_web::web_close_app(h));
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
            css.contains("--tilo-accent:") && css.contains("--tilo-accent-ink:"),
            "{root}: missing theme tokens in css"
        );
        let h = u32::try_from(answer["handle"].as_u64().expect("handle")).expect("u32 handle");
        assert!(tilolang_web::web_close_app(h));
    }
}

#[test]
fn disk_usage_uses_the_folder_actions_as_the_chart_legend() {
    let app = open(
        &files_json(&app_files()),
        "apps/tl/disk-usage",
        r#"{"scenario":"a home folder measured","width":390,"height":844}"#,
    );
    let body = app["body"].as_str().expect("measured folder");
    assert!(body.contains(r#"aria-label="208.9 GB""#));
    assert!(body.contains("<title>Projects 84.2 GB (40%)</title>"));
    assert!(!body.contains("w-chart-legend"));
    let mut rows = body.split(r#"<div class="w-list-row"#).skip(1);
    let projects = rows.next().expect("largest folder");
    assert!(projects.contains(">Projects<") && projects.contains(">40%<"));
    assert!(projects.contains("var(--tilo-series-0)"));
    let files = rows
        .find(|row| row.contains(">Files in this folder<"))
        .expect("loose files");
    assert!(!files.contains("w-row-chevron"));
    let tag = projects.split_once('>').expect("folder button").0;
    assert_eq!(fire(handle(&app), tag)["pressed"][0]["action"], "drill");
}

#[test]
fn desktop_and_calculator_keep_their_specialized_controls_on_the_page() {
    let files = files_json(&app_files());
    let desktop = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"the macos preset","width":960,"height":800}"#,
    );
    assert_eq!(desktop["ok"], true, "{}", desktop["message"]);
    let body = desktop["body"].as_str().expect("a body");
    assert!(body.contains(r#"data-ground="wallpaper""#));
    let bar = body
        .split_once("class=\"w-window-bar\"")
        .expect("the window bar")
        .1
        .split_once("</header>")
        .unwrap()
        .0;
    let lights = bar.find("window-light close").expect("a close light");
    assert!(lights < bar.find("w-window-title").expect("window title"));
    let dock = body.split_once("w-drag-run").expect("a dock").1;
    assert!(dock.matches("w-magnify tiled").count() >= 4);
    assert!(dock.matches("tile-mark").count() >= 4);
    let open_menu = |name: &str| -> Json {
        let label = format!(">{name}<");
        let key = body
            .split("<button ")
            .filter_map(|tag| tag.split_once("</button>").map(|(button, _)| button))
            .find(|tag| tag.contains(&label))
            .and_then(|tag| tag.split_once(r#"data-k=""#))
            .and_then(|(_, key)| key.split('"').next())
            .unwrap_or_else(|| panic!("missing {name} menu"));
        let cmd = serde_json::json!({"kind":"menu_toggle","key":key});
        serde_json::from_str(&tilolang_web::web_act(handle(&desktop), &cmd.to_string()))
            .expect("open menu")
    };
    let view = open_menu("View");
    let menu = view["body"].as_str().expect("View menu");
    assert!(menu.contains(">History of this window<") && menu.contains(">Full screen<"));
    let opened = open_menu("File");
    let make = opened["body"]
        .as_str()
        .and_then(|body| body.split_once(">Make</span></summary>"))
        .and_then(|(_, rows)| rows.split_once("</details>"))
        .expect("commands for making something from the note");
    assert!(make.0.contains(">Task<") && make.0.contains(r#"data-ev="choose""#));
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
    for pad in [body, narrow.as_str()] {
        assert!(button_with_label(pad, ">7<").contains("w-btn key large"));
        for op in ["÷", "×", "−", "+"] {
            assert!(
                button_with_label(pad, &format!(">{op}<")).contains("w-btn key operator large")
            );
        }
        assert!(button_with_label(pad, ">=<").contains("w-btn key primary large"));
    }
    let wide = resize(1280);
    assert!(wide.contains(">sin<") && !wide.contains("Functions"));
    assert!(tilolang_web::app_close(handle(&calculator)));
}

#[test]
fn launch_cards_adapt_to_the_pane_and_files_keep_their_phone_grid() {
    let files = files_json(&app_files());
    let start = "an empty shell's start cards";
    for (app, scenario, width, height, minimum, descriptions) in [
        ("apps/tl/shell", start, 390, 568, "6.5rem", false),
        ("apps/tl/shell", start, 844, 390, "6.5rem", false),
        ("apps/tl/shell", start, 1280, 800, "13rem", true),
        ("apps/tl/files", "a grid of files", 390, 568, "8rem", false),
    ] {
        let page = open(
            &files,
            app,
            &serde_json::json!({"scenario":scenario,"width":width,"height":height}).to_string(),
        );
        assert_eq!(page["ok"], true, "{}", page["message"]);
        let body = page["body"].as_str().unwrap();
        if app == "apps/tl/shell" {
            let (header, _) = body.split_once("Start something").expect("desktop heading");
            assert!(header.contains(r#"class="w-page""#));
        }
        let grid = body.split_once(r#"class="w-grid""#).expect("cards").1;
        let (attributes, cards) = grid.split_once('>').unwrap();
        assert!(
            attributes.contains(&format!("--grid-min:{minimum};")),
            "{app}: {attributes}"
        );
        if app == "apps/tl/shell" {
            // The shortcuts lead the page. Recent items and setup actions
            // below the grid are rows too, without app artwork.
            let mut buttons = cards
                .split(r#"<div class="w-list-row "#)
                .skip(1)
                .filter(|row| {
                    row.split_once("w-row-main")
                        .is_some_and(|(leading, _)| leading.contains("app-tile"))
                });
            for (name, destination) in [("Notes", "notes"), ("Tasks", "tasks")] {
                let (tag, body) = buttons
                    .next()
                    .expect("app shortcut")
                    .split_once('>')
                    .unwrap();
                assert!(tag.contains(&format!(r#"aria-label="{name}""#)), "{tag}");
                assert!(tag.contains(r#"role="button""#), "{name} {tag}");
                assert!(!tag.contains("aria-pressed"), "{name} launches an app");
                assert!(
                    tag.contains(r#"tabindex="0""#)
                        && tag.contains(r#"data-a="fire""#)
                        && tag.contains(r#"data-ev="activate""#),
                    "{tag}"
                );
                assert!(body.contains(&format!(">{name}</span>")), "{name}");
                let reply = fire(handle(&page), tag);
                let calls = reply["pressed"].as_array().expect("launch action");
                assert_eq!(calls.len(), 1, "{name} {calls:?}");
                assert_eq!(calls[0]["app"], "so.tilo.session", "{calls:?}");
                assert_eq!(calls[0]["action"], "launchpad", "{calls:?}");
                assert_eq!(calls[0]["argument"]["card"], destination, "{calls:?}");
            }
            assert!(buttons.next().is_none(), "only two launch cards");
            assert_eq!(cards.contains("Write ideas down"), descriptions);
            assert_eq!(cards.contains("Plan what to do next"), descriptions);
        } else {
            let (tag, body) = cards
                .split_once(r#"<section class="w-card interactive""#)
                .expect("file card")
                .1
                .split_once('>')
                .unwrap();
            assert!(!tag.contains(r#"role="button""#), "{tag}");
            let card = body.split_once("</section>").unwrap().0;
            assert!(card.contains(r#"role="toolbar""#) && card.contains("<button "));
        }
        assert!(tilolang_web::app_close(handle(&page)));
    }
}

#[test]
fn a_banner_names_its_source_and_keeps_both_responses_available() {
    let files = serde_json::json!({
        "apps/tl/drafts/app.tl": r#"app so.tilo.drafts "Drafts" ()
type Draft {
    result: Text = "Unsent"
}
root Draft
default view draft for Draft
action save(d: Draft) {
    d.result = "Saved"
}
action send(d: Draft) {
    d.result = "Sent"
}
view draft(d: Draft) {
    ui.Banner(
        "Check the recipients",
        source: "Mail & Calendar",
        kind: .warning,
        message: d.result,
        action: "Send anyway",
        secondary_action: "Save draft",
        in_place: true,
    ) {
        on act: send(d)
        on secondary_act: save(d)
    }
}
"#,
    });
    let page = open(&files.to_string(), "apps/tl/drafts", "");
    let h = handle(&page);
    let html = page["body"].as_str().expect("draft");
    assert!(
        html.contains(r#"role="alert""#) && html.contains("Mail &amp; Calendar"),
        "{html}"
    );
    let saved = fire(h, button_with_label(html, "Save draft"));
    let html = saved["body"].as_str().expect("saved draft");
    assert!(html.contains("Saved"), "{html}");
    let sent = fire(h, button_with_label(html, "Send anyway"));
    assert!(sent["body"].as_str().expect("sent draft").contains("Sent"));
    tilolang_web::app_close(h);
}

#[test]
fn a_card_keeps_an_independent_action_in_its_body_accessible() {
    let files = serde_json::json!({
        "apps/tl/shelf/app.tl": r#"app so.tilo.shelf "Shelf" ()
type Book {
    page: Int
}
root Book
default view shelf for Book
action resume(b: Book) {
    b.page = 10
}
action restart(b: Book) {
    b.page = 1
}
view shelf(b: Book) {
    ui.Card(accessible_name: "Field guide") {
        on activate: resume(b)
        body: {
            row {
                ui.Text("Field guide")
                ui.Button("Start over") {
                    on press: restart(b)
                }
            }
        }
    }
}
"#,
    });
    let page = open(&files.to_string(), "apps/tl/shelf", "");
    let h = handle(&page);
    let html = page["body"].as_str().expect("shelf");
    let (card, body) = html
        .split_once(r#"<section class="w-card interactive""#)
        .expect("book")
        .1
        .split_once('>')
        .unwrap();
    assert!(!card.contains(r#"role="button""#), "{card}");
    let inner = body.split_once("</section>").unwrap().0;
    let (button, label) = inner
        .split_once("<button ")
        .unwrap()
        .1
        .split_once('>')
        .unwrap();
    assert!(label.starts_with("<span>Start over</span></button>"));
    assert_eq!(fire(h, button)["pressed"][0]["action"], "restart");
    assert!(tilolang_web::app_close(h));
}

#[test]
fn desktop_editor_moves_a_dock_but_rejects_a_bar_on_a_side_edge() {
    let files = files_json(&app_files());
    let page = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"editing the desktop","width":1120,"height":730}"#,
    );
    let body = page["body"].as_str().expect("editor");
    let side = body.split_once(r#"data-at="trailing""#).unwrap().1;
    let lane = side
        .split('<')
        .find(|tag| tag.contains("data-guide-for="))
        .unwrap();
    let key = |tag: &str| {
        tag.split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap()
            .to_owned()
    };
    let drop_on_side = |title: &str| {
        let handle_tag = body
            .split('<')
            .find(|tag| {
                tag.contains("w-drag-source") && tag.contains(&format!("data-title=\"{title}\""))
            })
            .unwrap();
        let cmd = serde_json::json!({
            "kind":"fire", "event":"drop", "key":key(lane), "source":key(handle_tag), "value":[22,40]
        });
        let result: Json =
            serde_json::from_str(&tilolang_web::web_act(handle(&page), &cmd.to_string())).unwrap();
        assert_eq!(result["ok"], true, "{}", result["message"]);
        result["body"].as_str().unwrap().to_owned()
    };
    let check_selection = |html: &str, edge: &str| {
        let mut selected = html
            .split('<')
            .filter(|tag| tag.contains("w-chrome-body") && tag.contains(" data-selected"));
        let surface = selected.next().expect("a selected surface");
        assert!(
            surface.contains(&format!("data-edge=\"{edge}\"")),
            "{surface}"
        );
        assert!(
            selected.next().is_none(),
            "only the edited surface is marked"
        );
    };
    check_selection(body, "bottom");
    let refused = drop_on_side("Top bar");
    assert!(refused.contains(r#"data-edge="bottom""#));
    assert!(!refused.contains(r#"data-edge="trailing""#));
    let moved = drop_on_side("Dock");
    check_selection(&moved, "trailing");
    assert!(moved.contains(r#"data-edge="trailing""#));
    assert!(!moved.contains(r#"data-edge="bottom""#));
    assert!(moved.contains(r#"data-edge="leading""#));
    assert!(tilolang_web::app_close(handle(&page)));
}

#[test]
fn a_window_tab_activates_and_closes_its_own_place() {
    let page = open(
        &files_json(&app_files()),
        "apps/tl/shell",
        r#"{"scenario":"a window of several places","width":1280,"height":800}"#,
    );
    assert_eq!(page["ok"], true, "{}", page["message"]);
    let body = page["body"].as_str().unwrap();
    let strip = body
        .split_once(r#"role="tablist""#)
        .unwrap()
        .1
        .split_once("</div>")
        .unwrap()
        .0;
    let tabs: Vec<_> = strip
        .split("<button")
        .filter(|tag| tag.contains(r#"role="tab""#))
        .collect();
    let close = button_with_label(strip, r#"data-ev="close""#);
    assert_eq!(tabs.len(), 3);
    assert!(tabs[0].contains(r#"aria-selected="true""#));
    assert_eq!(strip.matches(r#"aria-selected="true""#).count(), 1);
    let answer = fire(handle(&page), tabs[1]);
    let call = &answer["pressed"][0];
    assert_eq!(call["action"], "activate", "{call}");
    assert_eq!(call["resource"], "shell:place:p-1", "{call}");
    let stale = tabs[1].replace(r#"data-val=""#, r#"data-val="removed-"#);
    let rejected = fire(handle(&page), &stale);
    assert_eq!(rejected["pressed"], serde_json::json!([]));
    let stale = close.replace(r#"data-val=""#, r#"data-val="removed-"#);
    assert_eq!(
        fire(handle(&page), &stale)["pressed"],
        serde_json::json!([])
    );
    let answer = fire(handle(&page), close);
    let call = &answer["pressed"][0];
    assert_eq!(call["action"], "close", "{call}");
    assert_eq!(call["resource"], "shell:place:p-0", "{call}");
    assert!(tilolang_web::app_close(handle(&page)));
}

#[test]
fn a_docked_strip_only_meets_the_display_opposite_the_dock() {
    let files = files_json(&app_files());
    for (scenario, leading, trailing) in [
        ("the dock on the left", false, true),
        ("the dock on the right", true, false),
        ("three strips of places", true, true),
    ] {
        let page = open(
            &files,
            "apps/tl/shell",
            &serde_json::json!({"scenario":scenario,"width":1280,"height":800}).to_string(),
        );
        assert_eq!(page["ok"], true, "{}", page["message"]);
        let tag = page["body"]
            .as_str()
            .unwrap()
            .split_once("<section class=\"w-window-frame")
            .expect("one standing strip")
            .1
            .split_once('>')
            .unwrap()
            .0;
        assert_eq!(tag.contains("data-square-leading"), leading, "{scenario}");
        assert_eq!(tag.contains("data-square-trailing"), trailing, "{scenario}");
        assert!(tilolang_web::app_close(handle(&page)));
    }
}

#[test]
fn taskbar_shortcut_takes_its_own_window_and_restores_it() {
    let app = open(
        &files_json(&app_files()),
        "apps/tl/shell",
        r#"{"scenario":"the windows preset","width":1280,"height":800}"#,
    );
    let h = handle(&app);
    let initial = app["body"].as_str().unwrap();
    let notes = button_with_label(initial, r#"aria-description="Minimize Q3 plan""#);
    let minimized = fire(h, notes);
    let body = minimized["body"].as_str().unwrap();
    assert!(body.contains(r#"data-flight-to="p-0""#));
    assert!(body.contains(r#"data-keep="tasks""#));
    assert_eq!(body.matches(r#"data-landing="p-0""#).count(), 1);
    assert_eq!(
        body.matches("class=\"w-magnify ").count(),
        initial.matches("class=\"w-magnify ").count()
    );
    let restore = button_with_label(body, r#"aria-description="Restore Q3 plan""#);
    let restored = fire(h, restore);
    let body = restored["body"].as_str().unwrap();
    assert!(!body.contains("data-landing="));
    assert!(body.contains(r#"data-keep="p-0""#));
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn taskbar_highlights_only_the_front_app() {
    let files = files_json(&app_files());
    let desktop = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"the windows preset","width":1280,"height":800}"#,
    );
    assert_eq!(desktop["ok"], true, "{}", desktop["message"]);
    let body = desktop["body"].as_str().expect("shell page");
    let mut active = body
        .split("<div class=\"w-magnify tiled")
        .skip(1)
        .filter(|tile| {
            tile.split_once('>')
                .is_some_and(|(tag, _)| tag.contains("data-active"))
        });
    let notes = active.next().expect("a highlighted taskbar tile");
    assert!(notes.split_once('>').unwrap().0.contains("data-fixed"));
    assert!(notes.split_once("</button>").unwrap().0.contains("Notes"));
    assert!(active.next().is_none());
    let status = r#"aria-label="Quick settings, Volume, 62%, 76%, on the battery""#;
    let control = body
        .split_once(status)
        .expect("combined readings")
        .1
        .split_once("</button>")
        .unwrap()
        .0;
    assert_eq!(control.matches("<svg").count(), 2);
    assert!(control.contains(">76%"), "{control}");
    // A small tablet folds quiet status controls into the clock menu.
    for (width, packed) in [(420, true), (1280, false)] {
        let resized: Json =
            serde_json::from_str(&tilolang_web::app_resize(handle(&desktop), width, 800)).unwrap();
        let dock = resized["body"]
            .as_str()
            .unwrap()
            .split_once(r#"aria-label="Dock""#)
            .unwrap()
            .1;
        assert!(dock.contains("4:28 PM"));
        assert_eq!(dock.contains(r#"aria-label="Notifications""#), !packed);
        assert!(dock.contains(r#"aria-label="Tasks""#));
        assert_eq!(dock.contains(status), !packed);
    }
    assert!(tilolang_web::app_close(handle(&desktop)));
}

#[test]
fn quick_settings_keeps_the_note_under_the_panel() {
    let page = open(
        &files_json(&app_files()),
        "apps/tl/shell",
        r#"{"scenario":"quick settings above the taskbar","root":"layout","width":1280,"height":800}"#,
    );
    let body = page["body"].as_str().expect("desktop");
    assert!(body.contains("Q3 plan"));
    let panel = body
        .split_once("data-panel-dismiss")
        .expect("utility panel")
        .1;
    assert!(panel.contains(r#"aria-label="Quick settings""#));
    assert!(panel.contains("62%"));
    assert!(tilolang_web::app_close(handle(&page)));
}

#[test]
fn dock_alerts_name_the_app_and_explain_the_attention_dot() {
    let page = open(
        &files_json(&app_files()),
        "apps/tl/shell",
        r#"{"scenario":"a full dock","root":"layout","width":1280,"height":800}"#,
    );
    let body = page["body"].as_str().expect("desktop");
    let shortcut = |name: &str| {
        body.split('<')
            .find(|tag| {
                tag.starts_with("button ") && tag.contains(&format!(r#"aria-label="{name}""#))
            })
            .expect("named dock shortcut")
    };
    let chat = shortcut("Chat needs attention");
    assert!(chat.contains("data-attention") && chat.contains(r#"data-unread="alert""#));
    let mail = shortcut("Mail, 12 new");
    assert!(mail.contains(r#"data-unread="12""#) && !mail.contains("data-attention"));
    assert!(tilolang_web::web_close_app(handle(&page)));
}

#[test]
fn minimizing_the_front_window_reveals_the_recent_app_and_updates_dock_descriptions() {
    let files = files_json(&app_files());
    // The two Notes places precede Chat in storage, but Chat was used more
    // recently than the second note. On a compact display only one can show.
    let app = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"the traditional desktop","width":390,"height":844}"#,
    );
    let h = handle(&app);
    let body = |page: &Json| {
        page.get("body")
            .and_then(Json::as_str)
            .expect("desktop")
            .to_owned()
    };
    let initial = body(&app);
    assert!(initial.contains(r#"data-keep="p1""#));
    assert!(initial.contains(r#"aria-description="Switch to Lentil soup""#));
    let mail = initial
        .split('<')
        .find(|tag| tag.starts_with("button ") && tag.contains(r#"data-icon="mail""#))
        .expect("Mail shortcut");
    assert!(mail.contains(r#"data-unread="3""#));
    assert!(mail.contains(r#"aria-label="Mail, 3 new""#));
    let minimize = initial
        .split('<')
        .find(|tag| tag.starts_with("button ") && tag.contains(r#"aria-label="Minimize""#))
        .expect("front minimize button");
    let next = body(&fire(h, minimize));
    assert!(next.contains(r#"data-landing="p1""#));
    assert!(next.contains(r#"data-keep="p3""#));
    assert!(next.contains(r#"aria-description="Switch to Q3 plan""#));
    let restore = next
        .split('<')
        .find(|tag| tag.starts_with("button ") && tag.contains(r#"aria-label="Restore Q3 plan"#))
        .expect("restore the first note");
    let back = body(&fire(h, restore));
    assert!(back.contains(r#"data-keep="p1""#));
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn switcher_uses_window_keys_as_picture_sources_only() {
    let files = files_json(&app_files());
    let app = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"the switcher, two windows","width":1280,"height":800}"#,
    );
    let body = app["body"].as_str().expect("shell page");
    for key in ["w1", "w9"] {
        assert!(body.contains(&format!(r#"data-window-picture="{key}""#)));
        assert!(!body.contains(&format!(">{key}</div>")));
    }
    assert!(tilolang_web::web_close_app(handle(&app)));
}

#[test]
fn notification_actions_and_preview_privacy_across_shell_sizes() {
    let files = files_json(&app_files());
    for width in [390, 1280] {
        let scenario = |name: &str| {
            open(
                &files,
                "apps/tl/shell",
                &format!(r#"{{"scenario":"{name}","root":"layout","width":{width},"height":844}}"#),
            )
        };
        for (name, visible) in [("a banner", false), ("the banners", true)] {
            let page = scenario(name);
            let body = page["body"].as_str().expect("banner");
            assert!(body.contains("Build failed"));
            assert_eq!(
                body.contains("The link check found 4 broken links."),
                visible
            );
            assert!(tilolang_web::web_close_app(handle(&page)));
        }

        let page = scenario("the notification centre");
        let shell = handle(&page);
        let body = page["body"].as_str().expect("centre");
        assert_eq!(body.matches(r#"aria-label="Unread""#).count(), 7);
        assert!(body.contains("Fieldwork filed 3 threads into Receipts."));
        assert!(!body.contains(">Hand to agent<"));
        let key = body
            .split('<')
            .find(|tag| tag.contains(r#"aria-label="Actions for Three threads filed""#))
            .and_then(|tag| tag.split_once(r#"data-k=""#))
            .and_then(|(_, key)| key.split('"').next())
            .expect("notice actions");
        let cmd = serde_json::json!({"kind":"menu_toggle","key":key});
        let opened: Json =
            serde_json::from_str(&tilolang_web::web_act(shell, &cmd.to_string())).expect("menu");
        let menu = opened["body"].as_str().expect("open menu");
        assert!(menu.contains(">Hand to agent<") && menu.contains(">Dismiss<"));
        assert!(tilolang_web::web_close_app(shell));

        let read = scenario("the notification centre, all read");
        assert!(
            !read["body"]
                .as_str()
                .unwrap()
                .contains(r#"aria-label="Unread""#)
        );
        assert!(tilolang_web::web_close_app(handle(&read)));
    }
}

#[test]
fn dock_menu_edits_the_selected_shortcut() {
    let files = files_json(&app_files());
    let initial = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"the dock on the left","width":1280,"height":800}"#,
    );
    let shell = handle(&initial);
    let key = initial["body"]
        .as_str()
        .and_then(|html| html.split_once(r#"data-title="Notes""#))
        .and_then(|(_, rest)| rest.split('>').nth(1))
        .and_then(|tag| tag.split_once(r#"data-ctx-menu=""#))
        .and_then(|(_, rest)| rest.split('"').next())
        .expect("Notes shortcut menu");
    let cmd = serde_json::json!({"kind":"menu_open","key":key});
    let opened: Json = serde_json::from_str(&tilolang_web::web_act(shell, &cmd.to_string()))
        .expect("open dock commands");
    let menu = opened["body"]
        .as_str()
        .expect("shell with commands")
        .split_once("w-ctx-popup")
        .expect("open menu")
        .1;
    assert!(menu.contains("Remove from the dock"));
    assert!(menu.contains("Launch checklist"));
    assert!(menu.contains(r#"aria-checked="true""#));
    let edited = fire(shell, button_with_label(menu, "Edit desktop"));
    let editor = edited["body"].as_str().expect("shortcut inspector");
    assert!(editor.contains("Back to dock") && editor.contains("Move later"));
    assert!(!editor.contains("w-ctx-popup"));
    tilolang_web::app_close(shell);
}

#[test]
fn minimize_lands_on_its_restore_tile_and_releases_the_frame() {
    for (width, height) in [(1280, 800), (390, 844), (320, 640)] {
        minimize_and_restore(width, height);
    }
}

fn minimize_and_restore(width: u32, height: u32) {
    fn body(answer: &Json) -> &str {
        answer["body"].as_str().expect("shell page")
    }
    let files = files_json(&app_files());
    let initial = open(
        &files,
        "apps/tl/shell",
        &format!(r#"{{"scenario":"the macos preset","width":{width},"height":{height}}}"#),
    );
    let shell = handle(&initial);
    let pins = body(&initial)
        .split('<')
        .find(|tag| tag.contains("w-drag-run") && tag.contains("data-reorder"))
        .expect("pinned apps");
    // Six enlarged tiles also need to give up the gaps at 390 px to avoid clipping on hover.
    assert_eq!(pins.contains("data-gapless"), matches!(width, 320 | 390));
    let minimize = body(&initial)
        .split('<')
        .find(|tag| {
            tag.contains("window-light minimize") && tag.contains("aria-label=\"Minimize\"")
        })
        .expect("minimize button");
    let held = if width == 390 {
        let key = body(&initial)
            .split('<')
            .find(|tag| tag.contains(r#"aria-label="Window""#) && tag.contains("menu_toggle"))
            .and_then(|tag| tag.split_once(r#"data-k=""#))
            .and_then(|(_, key)| key.split('"').next())
            .expect("compact Window menu");
        let cmd = serde_json::json!({"kind":"menu_toggle","key":key});
        let opened: Json = serde_json::from_str(&tilolang_web::web_act(shell, &cmd.to_string()))
            .expect("open Window");
        let menu = body(&opened);
        assert!(menu.contains(">New window<") && menu.contains(">Search this window<"));
        let edit = menu
            .split_once(">Edit</span></summary>")
            .and_then(|(_, rows)| rows.split_once("</details>"))
            .expect("compact Edit menu")
            .0;
        for command in ["Undo", "Redo", "Cut", "Copy", "Paste", "Select all"] {
            assert!(edit.contains(&format!(">{command}<")), "missing {command}");
        }
        assert!(menu.contains(">History of this window<") && menu.contains(">Full screen<"));
        let command = menu
            .split("<button ")
            .find(|tag| tag.contains(">Minimize<") && tag.contains(r#"data-ev="choose""#))
            .expect("minimize the focused document from its menu");
        fire(shell, command)
    } else {
        fire(shell, minimize)
    };
    let frame = body(&held)
        .split('<')
        .find(|tag| tag.contains("data-departed"))
        .expect("departing window");
    let target = frame
        .split_once("data-flight-to=\"")
        .expect("departing window names its dock target")
        .1
        .split_once('"')
        .expect("dock target attribute has a closing quote")
        .0;
    assert!(!target.is_empty());
    assert!(body(&held).contains(&format!("data-landing=\"{target}\"")));
    assert!(body(&held).contains(r#"<span class="w-dock-miniature" aria-hidden="true">"#));
    if width == 390 {
        for part in ["w-scroll", "w-magnify"] {
            assert!(
                body(&held)
                    .split('<')
                    .any(|tag| { tag.contains(part) && tag.contains(r#"data-keep="restore""#) })
            );
        }
    }
    let landed = fire(shell, &format!("{frame} data-ev=\"departed\""));
    assert!(!body(&landed).contains("data-departed"));
    let restore = body(&landed)
        .split('<')
        .find(|tag| tag.starts_with("button ") && tag.contains("aria-label=\"Restore "))
        .expect("restore tile");
    let restored = fire(shell, restore);
    assert!(!body(&restored).contains("data-landing="));
    assert!(body(&restored).contains(&format!("data-flight-from=\"{target}\"")));
    assert_eq!(
        body(&restored).matches("window-light minimize").count(),
        body(&initial).matches("window-light minimize").count()
    );
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn dock_resize_previews_cancels_and_commits_in_shell() {
    check_dock_resize("the windows preset", |travel| [0.5, 0.75 - travel]);
    check_dock_resize("the macos preset", |travel| [0.5, 0.75 - travel]);
    check_dock_resize("a side dock on its own", |travel| [0.25 + travel, 0.5]);
}

fn check_dock_resize(scenario: &str, position: fn(f64) -> [f64; 2]) {
    fn markup(page: &Json) -> &str {
        page.get("body").and_then(Json::as_str).expect("shell page")
    }

    let files = files_json(&app_files());
    let options = serde_json::json!({"scenario":scenario, "width":1280, "height":800});
    let initial = open(&files, "apps/tl/shell", &options.to_string());
    let shell = handle(&initial);
    let grip = markup(&initial)
        .split('<')
        .find(|tag| tag.contains("data-drag-start") && tag.contains("Resize dock"))
        .expect("dock handle");
    let key = grip
        .split_once("data-k=\"")
        .expect("key")
        .1
        .split('"')
        .next()
        .expect("key value");
    let scale = |answer: &Json| {
        markup(answer)
            .split_once("w-magnify tiled")
            .expect("app tile")
            .1
            .split_once("style=\"zoom:")
            .expect("app tile")
            .1
            .split(';')
            .next()
            .expect("scale")
            .parse::<f64>()
            .expect("numeric scale")
    };
    let send = |event: &str, value: Json| {
        let cmd = serde_json::json!({"kind":"fire","key":key,"event":event,"value":value});
        let answer: Json = serde_json::from_str(&tilolang_web::web_act(shell, &cmd.to_string()))
            .expect("dock event response");
        assert_eq!(
            answer.get("ok").and_then(Json::as_bool),
            Some(true),
            "dock {event} failed in {scenario}: {:?}",
            answer.get("message").or_else(|| answer.get("error"))
        );
        answer
    };
    let gesture = |event: &str, travel: Option<f64>| {
        let answer = send(event, serde_json::json!(travel.map(position)));
        let shown = scale(&answer);
        if event == "drag" {
            let percent = (shown * 100.0).round();
            assert!(markup(&answer).contains(&format!(r#"aria-label="{percent}%""#)));
        }
        shown
    };
    assert!(grip.contains("data-hover"));
    let hover = |index: Option<i64>| {
        let answer = send("hover", serde_json::json!(index));
        assert_eq!(answer.get("pressed"), Some(&serde_json::json!([])));
        answer
    };
    let rails = |page: &Json| {
        markup(page)
            .split_once("Resize dock")
            .expect("resize handle")
            .1
            .split_once("</svg>")
            .expect("handle artwork")
            .0
            .to_owned()
    };
    let saved = scale(&initial);
    let aimed = hover(Some(1));
    assert_ne!(rails(&aimed), rails(&initial));
    assert!((scale(&aimed) - saved).abs() < 0.001);
    assert_eq!(rails(&hover(None)), rails(&initial));
    gesture("drag_start", Some(0.0));
    assert!((gesture("drag", Some(0.01)) - saved).abs() < 0.001);
    assert!((gesture("drag_end", Some(0.01)) - saved).abs() < 0.001);
    gesture("drag_start", Some(0.0));
    let preview = gesture("drag", Some(0.25));
    assert!(
        (preview - saved - 0.25).abs() < 0.001,
        "{preview} from {saved}"
    );
    assert!((gesture("drag_cancel", None) - saved).abs() < 0.001);
    gesture("drag_start", Some(0.0));
    assert!((gesture("drag_end", Some(0.25)) - preview).abs() < 0.001);
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn desktop_editor_moves_the_selected_shortcut_and_badge_between_docks() {
    let page = open(
        &files_json(&app_files()),
        "apps/tl/shell",
        r#"{"scenario":"editing a dock shortcut","width":1280,"height":800}"#,
    );
    let shell = handle(&page);
    let mail_tiles = |body: &str| {
        body.split('<')
            .filter(|tag| tag.starts_with("button ") && tag.contains(r#"data-icon="mail""#))
            .count()
    };
    let body = page["body"].as_str().unwrap();
    assert_eq!(mail_tiles(body), 1);
    // The style samples are choices, not extra launch buttons. Switching
    // them changes only the real shortcut, and keeps its unread count.
    let choose = |page: &Json, name: &str| {
        let label = format!(r#"aria-label="{name}""#);
        let body = page["body"].as_str().expect("shortcut inspector");
        let card = body
            .split('<')
            .find(|tag| tag.contains("w-card") && tag.contains(&label))
            .expect("badge choice");
        assert!(card.contains(r#"aria-pressed="false""#));
        let next = fire(shell, card);
        let after = next["body"].as_str().expect("updated inspector");
        assert!(
            after
                .split('<')
                .any(|tag| tag.contains(&label) && tag.contains(r#"aria-pressed="true""#))
        );
        assert_eq!(mail_tiles(after), 1);
        next
    };
    let dotted = choose(&page, "Dot");
    assert!(
        button_with_label(dotted["body"].as_str().unwrap(), r#"data-icon="mail""#)
            .contains("w-dot")
    );
    let hidden = choose(&dotted, "Off");
    let mail = button_with_label(hidden["body"].as_str().unwrap(), r#"data-icon="mail""#);
    assert!(!mail.contains("w-dot") && !mail.contains("w-badge"));
    let counted = choose(&hidden, "Count");
    let body = counted["body"].as_str().unwrap();
    assert!(button_with_label(body, r#"data-icon="mail""#).contains(">12</span>"));
    let moved = fire(shell, button_with_label(body, ">To bottom dock</span>"));
    let body = moved["body"].as_str().unwrap();
    assert_eq!(mail_tiles(body), 1);
    let (left, bottom) = body.split_once(r#"data-title="Dock""#).unwrap();
    assert!(!left.contains(r#"data-title="Mail""#));
    assert!(
        bottom
            .split_once(r#"data-title="Mail""#)
            .unwrap()
            .1
            .split("</button>")
            .next()
            .unwrap()
            .contains(">12</span>")
    );
    let back = fire(shell, button_with_label(body, ">To left dock</span>"));
    let body = back["body"].as_str().unwrap();
    assert_eq!(mail_tiles(body), 1);
    let (left, bottom) = body.split_once(r#"data-title="Dock""#).unwrap();
    assert!(
        left.split_once(r#"data-title="Mail""#)
            .unwrap()
            .1
            .split("</button>")
            .next()
            .unwrap()
            .contains(">12</span>")
    );
    assert!(!bottom.contains(r#"data-title="Mail""#));
    // Removing the last shortcut returns the still-open app to the running group.
    let removed = fire(shell, button_with_label(body, "Remove shortcut"));
    let body = removed["body"].as_str().unwrap();
    let (left, bottom) = body.split_once(r#"data-title="Dock""#).unwrap();
    assert_eq!(mail_tiles(left), 0);
    assert_eq!(mail_tiles(bottom), 1);
    assert!(!bottom.contains(r#"data-title="Mail""#));
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn moving_shortcuts_in_the_inspector_and_on_the_dock_changes_one_order() {
    fn run(body: &str, index: usize) -> (&str, Vec<&str>, Vec<&str>) {
        let part = body.split("class=\"w-drag-run\"").nth(index).unwrap();
        let key = part
            .split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let tags = part
            .split('<')
            .filter(|tag| tag.contains("data-run-item"))
            .collect::<Vec<_>>();
        let titles = tags
            .iter()
            .map(|tag| {
                tag.split_once("data-title=\"")
                    .unwrap()
                    .1
                    .split('"')
                    .next()
                    .unwrap()
            })
            .collect();
        let keys = tags
            .iter()
            .map(|tag| {
                tag.split_once("data-k=\"")
                    .unwrap()
                    .1
                    .split('"')
                    .next()
                    .unwrap()
            })
            .collect();
        (key, keys, titles)
    }
    let files = files_json(&app_files());
    let page = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"editing the desktop","width":1120,"height":730}"#,
    );
    let shell = handle(&page);
    let items = page["body"]
        .as_str()
        .unwrap()
        .split("<button")
        .find(|tag| tag.contains(r#"role="tab""#) && tag.contains(">Items</span>"))
        .unwrap();
    let editor = fire(shell, items);
    let body = editor["body"].as_str().unwrap();
    let move_item = |key: &str, source: &str, slot: &str| {
        let command =
            serde_json::json!({"kind":"fire","event":"drop","key":key,"source":source,"slot":slot});
        let result: Json =
            serde_json::from_str(&tilolang_web::web_act(shell, &command.to_string())).unwrap();
        assert_eq!(result["ok"], true, "{}", result["message"]);
        result["body"].as_str().unwrap().to_owned()
    };
    let (inspector, keys, initial) = run(body, 3);
    let (_, dock_keys, dock) = run(body, 2);
    assert_eq!(initial, dock);
    let stale = move_item(inspector, dock_keys[1], keys[4]);
    assert_eq!(run(&stale, 3).2, initial);
    let moved = move_item(inspector, keys[1], keys[4]);
    let (bar, updated, order) = run(&moved, 2);
    assert_eq!(order, ["Launcher", "Mail", "Chat", "Files", "Notes"]);
    assert_eq!(run(&moved, 3).2, order);
    let back = move_item(bar, updated[4], updated[1]);
    assert_eq!(run(&back, 3).2, initial);
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn desktop_editor_switches_layout_and_returns_to_the_same_choices_after_preview() {
    let files = files_json(&app_files());
    let mut page = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"choosing a desktop layout","width":1280,"height":800}"#,
    );
    let shell = handle(&page);
    let press = |page: &Json, name: &str| {
        let label = format!(r#"aria-label="{name}""#);
        let tag = page["body"]
            .as_str()
            .expect("desktop")
            .split('<')
            .find(|tag| tag.contains(&label) && tag.contains("data-ev="))
            .unwrap_or_else(|| panic!("missing {name}"));
        fire(shell, tag)
    };
    // The session already shows a floating desktop at startup. Choosing
    // Windows must still apply its taskbar and square maximize control.
    assert!(page["body"].as_str().unwrap().split('<').any(|tag| {
        tag.contains(r#"aria-label="Maximize""#) && tag.contains(r#"data-icon="square""#)
    }));
    for name in ["Canvas", "Strips", "Windows", "macOS"] {
        assert!(page["body"].as_str().unwrap().split('<').any(|tag| {
            tag.contains("w-card") && tag.contains(&format!(r#"aria-label="{name}""#))
        }));
    }
    page = press(&page, "macOS");
    let desk = page["body"].as_str().unwrap();
    assert!(desk.contains("window-light close"));
    assert!(desk.contains("Q3 plan"));
    page = press(&page, "Preview");
    assert!(!page["body"].as_str().unwrap().contains("w-card selected"));
    let resume = page["body"]
        .as_str()
        .unwrap()
        .split("<button")
        .find(|tag| {
            tag.split("</button>")
                .next()
                .unwrap()
                .contains("Edit desktop")
        })
        .expect("return to editor");
    page = fire(shell, resume);
    let restored = page["body"].as_str().unwrap();
    assert!(restored.contains(r#"aria-label="Canvas""#));
    assert!(
        restored
            .split('<')
            .any(|tag| tag.contains("w-card selected") && tag.contains(r#"aria-label="macOS""#))
    );
    page = press(&page, "Windows");
    let desk = page["body"].as_str().unwrap();
    assert!(desk.contains("Q3 plan"));
    assert!(!desk.contains("window-light close"));
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn desktop_editor_changes_window_controls_without_switching_presets() {
    let files = files_json(&app_files());
    let mut page = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"choosing a desktop style","width":1280,"height":800}"#,
    );
    let shell = handle(&page);
    for (style, icon) in [
        ("Windows", "square"),
        ("Frameless", ""),
        ("Tilo", "maximize-2"),
        ("macOS", "maximize-2"),
    ] {
        let label = format!(r#"aria-label="Window buttons: {style}""#);
        let card = page["body"]
            .as_str()
            .expect("editor")
            .split('<')
            .find(|tag| tag.contains(&label))
            .expect("window decoration choice");
        page = fire(shell, card);
        let body = page["body"].as_str().expect("updated desktop");
        assert!(body.split('<').any(|tag| tag.contains("w-card selected")
            && tag.contains(r#"aria-label="macOS""#)));
        let header = body
            .split_once(r#"class="w-window-bar""#)
            .and_then(|(_, rest)| rest.split_once("</header>"))
            .expect("live document header")
            .0;
        assert_eq!(header.contains("window-light close"), style == "macOS");
        let zoom = header
            .split('<')
            .find(|tag| tag.contains(r#"aria-label="Maximize""#));
        if icon.is_empty() {
            assert!(zoom.is_none());
            assert!(header.contains(r#"aria-label="This window""#));
        } else {
            assert!(
                zoom.expect("maximize")
                    .contains(&format!(r#"data-icon="{icon}""#))
            );
        }
    }
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn desktop_editor_shows_and_changes_the_actual_dock_fit() {
    fn fit_buttons(answer: &Json) -> Vec<&str> {
        answer["body"]
            .as_str()
            .expect("shell")
            .split_once("aria-label=\"Dock fit\"")
            .expect("dock settings")
            .1
            .split("</div>")
            .next()
            .expect("choices")
            .split("<button")
            .skip(1)
            .collect()
    }
    let files = files_json(&app_files());
    let initial = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"editing the desktop","width":1280,"height":800}"#,
    );
    let shell = handle(&initial);
    let editor = initial["body"].as_str().expect("dock editor");
    for caption in ["Dock edge", "Dock style", "Dock fit", "Dock material"] {
        assert!(
            editor.contains(&format!(">{caption}</span>")),
            "visible {caption}"
        );
        assert!(editor.contains(&format!(r#"aria-label="{caption}""#)));
    }
    let choices = fit_buttons(&initial);
    assert!(choices[0].contains("aria-checked=\"true\""));
    assert!(choices[1].contains("data-ev=\"press\""), "{}", choices[1]);
    let full = fire(shell, choices[1]);
    let updated = fit_buttons(&full);
    assert!(updated[1].contains("aria-checked=\"true\""));
    assert!(updated[0].contains("aria-checked=\"false\""));
    let size = full["body"]
        .as_str()
        .expect("editor")
        .split("<button")
        .find(|tag| tag.contains(r#"role="tab""#) && tag.contains(">Size</span>"))
        .expect("dock size tab");
    let sizes = fire(shell, size);
    let body = sizes["body"].as_str().expect("size controls");
    assert!(body.contains(r#"aria-valuetext="145%""#));
    assert!(body.contains(">145%</span>"));
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn quick_settings_volume_keeps_its_device_level_and_action() {
    let files = files_json(&app_files());
    let answer = open(
        &files,
        "apps/tl/shell",
        r#"{"scenario":"the quick settings, at work","width":1280,"height":800}"#,
    );
    let body = answer["body"].as_str().expect("shell");
    for level in ["62%", "80%"] {
        assert!(body.contains(&format!(">{level}</span>")));
    }
    let slider = body
        .split('<')
        .find(|tag| {
            tag.starts_with("input type=\"range\"") && tag.contains("aria-label=\"Volume\"")
        })
        .expect("volume control");
    for attribute in [
        "max=\"1\"",
        "value=\"0.62\"",
        "aria-valuetext=\"62%\"",
        "data-a=\"slide\"",
    ] {
        assert!(
            slider.contains(attribute),
            "missing {attribute} in {slider}"
        );
    }
    assert!(tilolang_web::app_close(handle(&answer)));
}

fn nav_item<'a>(answer: &'a Json, title: &str) -> &'a str {
    answer["body"]
        .as_str()
        .expect("page")
        .split("<button ")
        .find(|tag| {
            tag.starts_with("type=\"button\" class=\"w-nav-item")
                && tag
                    .split("</button>")
                    .next()
                    .is_some_and(|body| body.contains(&format!(">{title}</span>")))
        })
        .expect("navigation item")
        .split('>')
        .next()
        .expect("item attributes")
}

#[test]
fn mail_swipes_the_chosen_conversation_without_opening_it() {
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/mail",
        r#"{"scenario":"a mailbox on its own","width":390,"height":800}"#,
    );
    let h = handle(&initial);
    let check = |page: &Json, subject: &str, action: &str| {
        let row = page["body"]
            .as_str()
            .expect("mail")
            .split(r#"class="w-list-item""#)
            .skip(1)
            .find(|item| item.contains(subject))
            .expect("conversation");
        let resource = row
            .split_once("data-resource=\"")
            .expect("thread")
            .1
            .split('"')
            .next()
            .expect("id");
        let cue = row
            .split_once(r#"data-swipe="trailing""#)
            .expect("swipe action")
            .1
            .split('>')
            .next()
            .expect("tag");
        let result = fire(h, cue);
        let pressed = result["pressed"].as_array().expect("call");
        assert_eq!(pressed.len(), 1);
        assert_eq!(pressed[0]["action"], action);
        assert_eq!(
            pressed[0]["resource"],
            format!("tl:so.tilo.mail:{resource}")
        );
        assert_eq!(pressed[0]["opens"], false);
    };
    check(&initial, "Your lease renewal", "archive");
    let archive = fire(h, nav_item(&initial, "Archive"));
    check(&archive, "North Studio", "to_inbox");
    assert!(tilolang_web::app_close(h));
}

#[test]
fn mail_activates_only_a_thread_in_the_live_inbox() {
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/mail",
        r#"{"scenario":"a mailbox on its own","width":390,"height":800}"#,
    );
    let h = handle(&initial);
    let body = initial["body"].as_str().expect("inbox");
    let (head, rows) = body
        .split_once(r#"data-opens-item="activate""#)
        .expect("list");
    let list = head
        .rsplit_once("data-k=\"")
        .expect("inbox key")
        .1
        .split('"')
        .next()
        .expect("inbox");
    let row = |subject: &str| {
        rows.split("class=\"w-list-item\"")
            .skip(1)
            .find(|item| item.contains(subject))
            .expect("conversation")
            .split_once("data-k=\"")
            .expect("row key")
            .1
            .split('"')
            .next()
            .expect("row")
    };
    let send = |cmd: Json| {
        let result: Json =
            serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("response");
        assert_eq!(result["ok"], true, "{}", result["message"]);
        result["body"].as_str().expect("render").to_owned()
    };
    let activate = |key: &str| {
        send(serde_json::json!({"kind":"fire","key":list,"event":"activate","row":key}))
    };
    assert!(!activate("missing").contains("Dear Sam,"));
    assert!(activate(row("Your lease renewal")).contains("Dear Sam,"));
    let inbox = send(serde_json::json!({"kind":"back"}));
    assert!(!inbox.contains("Dear Sam,"));
    assert!(inbox.contains("Mill Lane Lettings") && inbox.contains("Mia Chen"));

    let press = |html: &str, label: &str| {
        fire(
            h,
            button_with_label(html, &format!("aria-label=\"{label}\"")),
        )["body"]
            .as_str()
            .expect("updated thread")
            .to_owned()
    };
    // A folded message still identifies its file. Only an open one
    // offers to open or save it.
    let attachment = |html: &str, expanded: bool| {
        let can_open = html.split(r#"class="w-list-row "#).skip(1).any(|row| {
            row.split_once('>').is_some_and(|(tag, body)| {
                tag.contains(r#"data-ev="activate""#)
                    && page_text(body).contains("Measurements.txt")
            })
        });
        assert_eq!(can_open, expanded, "open attachment");
        assert_eq!(
            html.contains(r#"aria-label="Save Measurements.txt""#),
            expanded,
            "save attachment"
        );
    };
    let thread = activate(row("Updated floor plans"));
    attachment(&thread, true);
    assert!(!thread.contains("another arrangement"));
    let older = press(&thread, "Expand message");
    assert!(older.contains("another arrangement"));
    let both = press(&older, "Expand all");
    assert!(both.contains("another arrangement"));
    attachment(&both, true);
    let newest = press(&both, "Collapse older");
    assert!(!newest.contains("another arrangement"));
    attachment(&newest, true);
    let closed = press(&newest, "Collapse message");
    attachment(&closed, false);
    assert!(page_text(&closed).contains("Measurements.txt"));
    let again = press(&closed, "Expand all");
    assert!(again.contains("another arrangement"));
    attachment(&again, true);
    assert!(tilolang_web::app_close(h));
}

#[test]
fn mail_opens_each_file_by_name_and_keeps_save_separate() {
    let page = open(
        &files_json(&app_files()),
        "apps/tl/mail",
        r#"{"scenario":"a letter with its papers","width":320,"height":568}"#,
    );
    let h = handle(&page);
    let body = page["body"].as_str().expect("letter");
    for name in [
        "Lease.md",
        "Mill Lane lease agreement for the coming year.txt",
    ] {
        let label = format!(r#"aria-label="Save {name}""#);
        let row = body
            .split(r#"class="w-list-row "#)
            .skip(1)
            .find(|row| row.contains(&label))
            .expect("file with its own Save button");
        let (tag, contents) = row.split_once('>').expect("file row");
        assert!(tag.contains(r#"tabindex="0""#));
        let save = button_with_label(contents, &label);
        assert!(save.contains(r#"data-ev="press""#));
        assert!(contents.contains(r#"class="w-row-trail" data-stop-prop="true""#));
        let opened = fire(h, tag);
        let calls = opened["pressed"].as_array().expect("open attachment");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["action"], "open_attachment");
        assert_eq!(calls[0]["argument"]["name"], name);
    }
    assert!(tilolang_web::app_close(h));
}

#[test]
fn mail_opens_a_single_inbox_and_switches_to_the_accounts_archive() {
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/mail",
        r#"{"scenario":"a mailbox on its own","width":1280,"height":800}"#,
    );
    let h = handle(&initial);
    let body = initial["body"].as_str().expect("mail");
    assert_eq!(body.matches(">Mill Lane Lettings</span>").count(), 1);
    assert!(body.contains("aria-label=\"Mill Lane Lettings\">ML</span>"));
    assert!(body.contains("w-list-row emphasized"));
    assert!(body.contains(r#"aria-label="Unread, flagged""#));
    assert_eq!(body.matches(r#"aria-label="Has attachments""#).count(), 2);
    assert!(
        body.contains(">Mill Lane lease agreement for the coming year</span><span>.txt</span>")
    );
    assert!(body.contains(">+1</span>"));
    assert!(body.contains("w-row-sub multiline"));
    assert!(body.contains("Mia Chen") && body.contains("Bo Rivera"));
    assert!(!body.contains("North Studio"));
    let archive = fire(h, nav_item(&initial, "Archive"));
    assert!(nav_item(&archive, "Archive").contains("aria-current=\"page\""));
    let body = archive["body"].as_str().expect("archive");
    assert!(body.contains("North Studio"));
    assert!(!body.contains("Mill Lane Lettings"));
    assert!(tilolang_web::app_close(h));
}

#[test]
fn music_marks_the_current_place_across_navigation_sections() {
    let files = files_json(&app_files());
    let initial = open(&files, "apps/tl/music", "");
    let h = handle(&initial);
    let home = nav_item(&initial, "Home");
    assert!(home.contains("aria-current=\"page\""), "{home}");
    let next = fire(h, nav_item(&initial, "Liked"));
    assert!(nav_item(&next, "Liked").contains("aria-current=\"page\""));
    assert!(!nav_item(&next, "Home").contains("aria-current"));
    assert!(tilolang_web::app_close(h));
}

#[test]
fn an_ebook_without_cover_art_still_has_a_titled_portrait_cover() {
    let files = files_json(&app_files());
    let library = open(
        &files,
        "apps/tl/ebook",
        r#"{"scenario":"a shelf with a book"}"#,
    );
    let art = library["body"]
        .as_str()
        .expect("library")
        .split_once("w-media-art portrait")
        .expect("portrait artwork")
        .1;
    assert!(
        art.split("</span>")
            .next()
            .expect("book jacket")
            .contains("The Tide Glass")
    );
    let h = handle(&library);
    let key = art
        .split_once(r#"data-menu-toggle=""#)
        .expect("book commands")
        .1
        .split('"')
        .next()
        .expect("command key");
    let cmd = serde_json::json!({"kind":"menu_toggle","key":key});
    let opened: Json =
        serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("book menu");
    let menu = opened["body"]
        .as_str()
        .expect("shelf")
        .split_once(r#"role="menu" data-menu-for="#)
        .expect("open commands")
        .1;
    let marked = fire(h, button_with_label(menu, ">Favorite<"));
    let book = button_with_label(
        marked["body"].as_str().expect("updated shelf"),
        "The Tide Glass",
    );
    assert!(book.contains(r#"aria-label="Favorite""#), "{book}");
    assert!(tilolang_web::app_close(handle(&library)));
}

#[test]
fn channel_creation_belongs_in_the_group_menu() {
    let files = files_json(&app_files());
    let chat = open(
        &files,
        "apps/tl/chat",
        r#"{"scenario":"a team's channels"}"#,
    );
    let html = chat["body"].as_str().expect("channel list");
    let group = html
        .split_once("<summary>Team</summary>")
        .expect("collapsible team")
        .1;
    let commands = group.split_once("role=\"menu\"").expect("group actions").1;
    let (menu, channels) = commands.split_once("</details>").expect("menu boundary");
    assert!(menu.contains("New text channel") && menu.contains("New voice channel"));
    let first = channels.split_once("</button>").expect("first channel").0;
    assert!(first.contains("w-nav-item") && first.contains(">design</span>"));
    assert!(tilolang_web::app_close(handle(&chat)));
}

fn files_view_command(page: u32, state: &Json, command: &str) -> Json {
    let body = state
        .get("body")
        .and_then(Json::as_str)
        .expect("Files view");
    let trigger = button_with_label(body, r#"aria-label="View options""#);
    let key = button_attr(trigger, "data-k");
    let cmd = serde_json::json!({"kind":"menu_open","key":key});
    let opened: Json = serde_json::from_str(&tilolang_web::web_act(page, &cmd.to_string()))
        .expect("View options response");
    assert_eq!(opened.get("ok"), Some(&Json::Bool(true)), "{opened}");
    let menu = opened
        .get("body")
        .and_then(Json::as_str)
        .expect("View options menu");
    fire(page, button_with_label(menu, &format!(">{command}<")))
}

#[test]
fn files_reads_the_same_kept_preview_in_rows_and_cards_only_while_presented() {
    use base64::Engine as _;
    let mut files = app_files();
    let scenario = files
        .get_mut("apps/tl/files/0008-large-file-rows.scenario.tl")
        .unwrap();
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a9X8AAAAASUVORK5CYII=";
    *scenario = scenario.replace(
        "zoom_in(f)",
        &format!(
            r#"
        for e in listing.entries {{
            if e.name == "Reeds.jpg" {{
                let photo = File.of_bytes("thumbnail.png", Bytes.from_base64("{png}"))
                s.previews.insert(Preview(path: e.path, modified: e.modified, file: photo))
            }}
            if e.name == "Estuary report.pdf" {{
                let text = File.of_text("wrong.png", "No image here")
                s.previews.insert(Preview(path: e.path, modified: e.modified, file: text))
            }}
        }}
        zoom_in(f)"#
        ),
    );
    let rows = open(
        &files_json(&files),
        "apps/tl/files",
        r#"{"scenario":"large file rows","width":390,"height":844}"#,
    );
    assert_eq!(rows["ok"], true, "{}", rows["message"]);
    let page = handle(&rows);
    let check = |answer: &Json| {
        let body = answer["body"].as_str().unwrap();
        assert!(!body.contains(png));
        let mut keys = Vec::new();
        for (before, _) in body.match_indices("data-portrait=\"") {
            let (prefix, portrait) = body.split_at(before);
            let key = prefix
                .rsplit_once("data-k=\"")
                .unwrap()
                .1
                .split('"')
                .next()
                .unwrap();
            let address = portrait.split('"').nth(1).unwrap();
            assert!(tilolang_web::web_media(page, address).is_empty());
            keys.push(key.to_owned());
        }
        assert_eq!(keys.len(), 2);
        assert!(tilolang_web::web_media(page, &keys[0]).is_empty());
        assert_eq!(
            tilolang_web::web_media(page, &keys[1]),
            base64::engine::general_purpose::STANDARD
                .decode(png)
                .unwrap()
        );
        keys.pop().unwrap()
    };
    let row = check(&rows);
    let cards = files_view_command(page, &rows, "Grid");
    assert!(cards["body"].as_str().unwrap().contains("w-kept-image"));
    let card = check(&cards);
    assert!(tilolang_web::web_media(page, &row).is_empty());
    assert!(tilolang_web::app_close(page));
    assert!(tilolang_web::web_media(page, &card).is_empty());
}

#[test]
fn files_list_zoom_keeps_selection_and_folder_artwork_at_every_size() {
    let mut state = open(
        &files_json(&app_files()),
        "apps/tl/files",
        r#"{"scenario":"large file rows","width":390,"height":844}"#,
    );
    let page = handle(&state);
    for (command, large) in [
        ("Actual size", false),
        ("Smaller", false),
        ("Larger", false),
        ("Larger", true),
    ] {
        state = files_view_command(page, &state, command);
        let body = state["body"].as_str().unwrap();
        assert!(body.contains(r#"data-list-value="~/Survey/Field notes.md" aria-current="true""#));
        for file in ["Originals.2026", "Estuary report.pdf", "Field notes.md"] {
            let row = body
                .split_once(&format!(r#"data-list-value="~/Survey/{file}""#))
                .expect("file")
                .1
                .split("data-list-value=")
                .next()
                .unwrap();
            assert!(
                row.contains("tile-mark") && row.contains("tilo-glyph"),
                "{file}"
            );
            assert_eq!(
                row.contains("file-preview large"),
                large,
                "{command} on {file}"
            );
            if file == "Estuary report.pdf" {
                assert_eq!(row.contains(">PDF<"), large);
            }
        }
    }
    assert!(tilolang_web::app_close(page));
}

#[test]
fn files_grid_zoom_resizes_the_artwork_and_preserves_selection() {
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/files",
        r#"{"scenario":"a grid of files","width":1280,"height":800}"#,
    );
    let page = handle(&initial);
    let mut state = fire(
        page,
        button_with_label(initial["body"].as_str().unwrap(), "Select Draft.pdf"),
    );
    for (command, size) in [
        ("Larger", "thumbnail"),
        ("Actual size", "preview"),
        ("Smaller", "large"),
    ] {
        state = files_view_command(page, &state, command);
        let body = state["body"].as_str().unwrap();
        for name in ["Originals", "Draft.pdf"] {
            let file = body
                .split_once(&format!(r#"aria-label="{name}""#))
                .unwrap()
                .1
                .split("</section>")
                .next()
                .unwrap();
            assert!(
                file.contains(&format!(r#"data-icon-size="{size}""#)) && file.contains("tile-mark"),
                "{command} on {name}"
            );
        }
        assert!(body.contains("Deselect Draft.pdf"));
    }
    assert!(tilolang_web::app_close(page));
}

#[test]
fn files_grid_selects_without_opening_and_keeps_the_other_files_selected() {
    let files = files_json(&app_files());
    let initial = open(
        &files,
        "apps/tl/files",
        r#"{"scenario":"a grid of files","width":1280,"height":800}"#,
    );
    let page = handle(&initial);
    let select = |state: &Json, label: &str| {
        let body = state["body"].as_str().expect("Files grid");
        let tag = body
            .split('<')
            .find(|tag| {
                tag.starts_with("button ") && tag.contains(&format!("aria-label=\"{label}\""))
            })
            .unwrap_or_else(|| panic!("missing {label}"));
        fire(page, tag)
    };
    let grid = initial["body"].as_str().expect("Files grid");
    assert!(
        grid.contains(">Workshop</h2>"),
        "the breadcrumb bar leaves the title to the inspector"
    );
    assert!(grid.contains("<dt>Items shown</dt><dd>8</dd>"));
    assert!(grid.contains(r#"data-copy-text="~/Workshop""#));
    let budget = grid
        .split_once(r#"aria-label="Budget for the November field workshop.csv""#)
        .expect("the full name stays available to assistive technology")
        .1
        .split("</section>")
        .next()
        .unwrap();
    assert!(budget.contains("w-path-lines") && budget.contains("<span>.csv</span>"));
    let directions = grid
        .split_once(r#"aria-label="WorkshopDirections2026.txt""#)
        .expect("exported filename")
        .1
        .split("</section>")
        .next()
        .unwrap();
    assert!(directions.contains("w-path-lines") && directions.contains("<span>.txt</span>"));
    let one = select(&initial, "Select Draft.pdf");
    let two = select(&one, "Select Originals");
    let body = two["body"].as_str().unwrap();
    assert!(body.contains("2 selected"));
    assert!(body.contains("Deselect Draft.pdf") && body.contains("Deselect Originals"));
    let remaining = select(&two, "Deselect Draft.pdf");
    let body = remaining["body"].as_str().unwrap();
    assert!(body.contains("1 selected") && body.contains("Deselect Originals"));
    assert!(!body.contains("<dt>Items shown</dt>"));
    let cleared = select(&remaining, "Deselect Originals");
    let summary = cleared["body"].as_str().unwrap();
    assert!(summary.contains("<dt>Items shown</dt><dd>8</dd>"));
    assert!(summary.contains(r#"data-copy-text="~/Workshop""#));
    assert!(tilolang_web::app_close(page));
}

#[test]
fn files_fits_source_to_the_preview_and_preserves_scrollable_lines() {
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/files",
        r#"{"scenario":"a source preview","width":1280,"height":800}"#,
    );
    let page = handle(&initial);
    let check = |view: &Json, width, height| {
        let body = view["body"].as_str().expect("Files");
        let preview = body
            .split_once("<pre class=\"w-code-pre\"")
            .expect("read-only code")
            .1
            .split_once("</pre>")
            .unwrap()
            .0;
        assert!(preview.contains("[station]") && preview.contains("channel = 2"));
        let limit = preview
            .split_once("max-block-size:")
            .unwrap()
            .1
            .split_once("lh")
            .unwrap()
            .0
            .parse::<usize>()
            .unwrap();
        let lines = preview.lines().count();
        if height < 600 {
            assert!(limit < lines, "{width}x{height} shows {limit} of {lines}");
        } else {
            assert!(limit >= lines, "{width}x{height} shows {limit} of {lines}");
        }
    };
    check(&initial, 1280, 800);
    for (width, height) in [(390, 844), (320, 568), (1280, 800)] {
        let resized = tilolang_web::app_resize(page, width, height);
        check(&serde_json::from_str(&resized).unwrap(), width, height);
    }
    assert!(tilolang_web::app_close(page));
}

#[test]
fn files_offers_the_selected_table_in_a_narrow_inspector() {
    let page = open(
        &files_json(&app_files()),
        "apps/tl/files",
        r#"{"scenario":"a table preview","width":720,"height":660}"#,
    );
    let body = page["body"].as_str().expect("Files");
    assert!(body.contains(r#"data-a="toggle_inspector""#));
    let panel = body.split_once("w-nav-inspector").expect("inspector").1;
    assert!(panel.contains(r#"data-placement="sheet""#));
    assert!(panel.contains(r#"scope="col">Depth (m)</th>"#));
    assert!(panel.contains(r#"class="w-sheet-cell num" data-cell="B2">1.24</td>"#));
    assert!(panel.contains("Pier, east"));
    assert!(tilolang_web::web_close_app(handle(&page)));
}

#[test]
fn files_marks_the_previewed_row_and_formats_its_modification_time() {
    let files = files_json(&app_files());
    let initial = open(
        &files,
        "apps/tl/files",
        r#"{"scenario":"a folder with a selection","width":1280,"height":800}"#,
    );
    let page = handle(&initial);
    let body = initial["body"].as_str().expect("Files");
    assert!(body.contains(r#"data-swap="~/Field guide/Field notes.txt""#));
    assert!(body.contains(r#"<span class="w-path"><span>North inlet</span><span>.csv</span>"#));
    assert!(
        body.contains(r#"data-list-value="~/Field guide/Field notes.txt" aria-current="true""#)
    );
    // Each row keeps its own artwork and a stroke-only fallback for
    // forced colours. In particular the PDF must not look like the text file.
    let mut marks = std::collections::HashSet::new();
    for file in [
        "Field notes.txt",
        "North inlet.csv",
        "Marsh at dawn.wav",
        "Print proof.pdf",
    ] {
        let row = body
            .split_once(&format!(r#"data-list-value="~/Field guide/{file}""#))
            .expect("file in the list")
            .1
            .split("data-list-value=")
            .next()
            .unwrap();
        let leading = row
            .split_once(r#"class="w-row-icon file-preview">"#)
            .expect("file artwork")
            .1
            .split("</span>")
            .next()
            .unwrap();
        assert!(
            leading.contains("tilo-glyph"),
            "no contrast fallback for {file}"
        );
        let mark = leading.split("</svg>").next().unwrap();
        assert!(mark.contains("tile-mark") && marks.insert(mark), "{file}");
    }
    let date = body
        .split_once("w-row-meta tone-neutral\">")
        .unwrap()
        .1
        .split('<')
        .next()
        .unwrap();
    assert!(!date.is_empty() && !date.ends_with('Z'), "{date}");
    let list = body
        .split('<')
        .find(|tag| tag.contains("data-select-many"))
        .expect("folder list");
    let key = list
        .split_once("data-k=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let cmd = serde_json::json!({"kind":"fire","key":key,"event":"selected_values","value":["~/Field guide/North inlet.csv","~/Field guide/Print proof.pdf"]});
    let answer: Json =
        serde_json::from_str(&tilolang_web::web_act(page, &cmd.to_string())).unwrap();
    let changed = answer["body"].as_str().expect("updated folder");
    for file in ["North inlet.csv", "Print proof.pdf"] {
        assert!(changed.contains(&format!(
            r#"data-list-value="~/Field guide/{file}" aria-current="true""#
        )));
    }
    assert!(
        !changed.contains(r#"data-list-value="~/Field guide/Field notes.txt" aria-current="true""#)
    );
    let compact: Json =
        serde_json::from_str(&tilolang_web::app_resize(page, 320, 568)).expect("narrow Files");
    let rows = compact["body"].as_str().expect("compact rows");
    let inlet = rows
        .split_once(r#"data-list-value="~/Field guide/North inlet.csv" aria-current="true""#)
        .expect("selection survives resize")
        .1
        .split("w-row-trail")
        .next()
        .unwrap();
    assert!(inlet.contains("w-path-lines"));
    assert!(inlet.contains("North ") && inlet.contains("inlet</span><span>.csv"));
    assert!(tilolang_web::app_close(page));
}

#[test]
fn cancelling_a_chat_revision_retains_the_message_and_its_reply() {
    let page = open(
        &files_json(&app_files()),
        "apps/tl/chat",
        r#"{"scenario":"a message made from another","width":390,"height":760}"#,
    );
    let h = handle(&page);
    let edit = button_with_label(page["body"].as_str().unwrap(), r#"aria-label="Edit""#);
    let editing = fire(h, edit);
    let body = editing["body"].as_str().unwrap();
    let field = body
        .split('<')
        .find(|tag| tag.starts_with("textarea ") && tag.contains("Edit message"))
        .unwrap();
    assert!(field.contains("autofocus") && field.contains("data-field-cancel"));
    assert_eq!(body.matches(r#"aria-label="Edit""#).count(), 1);
    let key = button_attr(field, "data-k");
    let act = |cmd: Json| {
        let result: Json =
            serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).unwrap();
        assert_eq!(result["ok"], true, "{result}");
        result
    };
    let blank = act(serde_json::json!({"kind":"edit","key":key,"mode":"edit","text":""}));
    assert!(button_with_label(blank["body"].as_str().unwrap(), ">Save<").contains("disabled"));
    let back = act(serde_json::json!({"kind":"fire","key":key,"event":"cancel","value":""}));
    let restored = back["body"].as_str().unwrap();
    assert!(!restored.contains("Edit message"));
    assert!(restored.contains("Can we move the account step to the end?"));
    assert!(restored.contains("Then let them in first and ask once they save something."));
    assert!(back["pressed"].as_array().unwrap().is_empty());
    assert!(tilolang_web::app_close(h));
}

#[test]
fn chat_message_actions_keep_their_names_and_use_the_shared_icon_face() {
    fn action<'a>(page: &'a Json, name: &str) -> &'a str {
        let label = format!(r#"aria-label="{name}""#);
        page["body"]
            .as_str()
            .expect("chat page")
            .split("<button ")
            .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
            .find(|tag| tag.contains("icon-only") && tag.contains(&label))
            .unwrap_or_else(|| panic!("missing message action {name}"))
    }
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/chat",
        r#"{"scenario":"a team's channels","viewerId":"robin","viewerName":"Leo","width":1050,"height":720}"#,
    );
    let h = handle(&initial);
    for name in ["Copy text", "Pin"] {
        let button = action(&initial, name);
        assert!(button.contains("w-btn plain"), "{button}");
    }
    let pinned = fire(h, action(&initial, "Pin"));
    let unpin = action(&pinned, "Unpin");
    assert!(unpin.contains("w-btn plain"), "{unpin}");
    assert!(tilolang_web::app_close(h));
}

#[test]
fn a_note_accepts_its_first_reaction_and_can_return_to_none() {
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/notes",
        r#"{"scenario":"a nested note","width":390,"height":844,"viewerId":"robin","viewerName":"Leo"}"#,
    );
    let h = handle(&initial);
    let picker = button_with_label(initial["body"].as_str().unwrap(), "data-emoji-picker");
    let added = fire(h, &format!(r#"{picker} data-val="👍🏽""#));
    let reaction = button_with_label(added["body"].as_str().unwrap(), r#"data-val="👍🏽""#);
    assert!(reaction.contains(r#"aria-pressed="true""#), "{reaction}");
    let removed = fire(h, reaction);
    let body = removed["body"].as_str().unwrap();
    assert!(!body.contains(r#"data-val="👍🏽""#));
    assert!(body.contains("data-emoji-picker"));
    assert!(tilolang_web::app_close(h));
}

#[test]
fn chat_reactions_toggle_on_the_message_and_keep_the_other_people() {
    fn party(page: &Json) -> &str {
        page["body"]
            .as_str()
            .expect("chat page")
            .split("<button ")
            .filter_map(|part| part.split_once("</button>").map(|(button, _)| button))
            .find(|tag| tag.contains("class=\"w-reaction\"") && tag.contains("data-val=\"🎉\""))
            .expect("Mia's message has a party reaction")
    }
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/chat",
        r#"{"scenario":"a team's channels","viewerId":"robin","viewerName":"Leo","width":390,"height":844}"#,
    );
    let h = handle(&initial);
    let before = party(&initial);
    assert!(before.contains("Leo") && before.contains("Ada"), "{before}");
    assert!(before.contains(r#"aria-pressed="false""#), "{before}");
    let joined = fire(h, before);
    assert!(party(&joined).contains(r#"aria-pressed="true""#));
    assert!(party(&joined).contains(">3</span>"), "{}", party(&joined));
    let left = fire(h, party(&joined));
    assert!(party(&left).contains(r#"aria-pressed="false""#));
    assert!(party(&left).contains(">2</span>"), "{}", party(&left));
    assert!(tilolang_web::app_close(h));
}

#[test]
fn a_picker_adds_a_toned_reaction_to_its_message() {
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/chat",
        r#"{"scenario":"a team's channels","width":390,"height":844}"#,
    );
    let h = handle(&initial);
    let picker = initial["body"]
        .as_str()
        .unwrap()
        .split("<button ")
        .filter_map(|part| part.split_once("</button>").map(|(tag, _)| tag))
        .find(|tag| tag.contains("data-emoji-picker"))
        .expect("message picker");
    let matches: Json = serde_json::from_str(&tilolang_web::web_emoji("thumbs", None, 3)).unwrap();
    let glyph = matches["choices"][0][0].as_str().unwrap();
    assert_eq!(glyph, "👍🏽");
    let joined = fire(h, &format!("{picker} data-val=\"{glyph}\""));
    assert!(joined["body"].as_str().unwrap().contains("data-val=\"👍🏽\""));
    assert!(tilolang_web::app_close(h));
}

#[test]
fn chat_thread_preview_uses_two_lines_in_compact_windows() {
    fn preview(page: &Json) -> &str {
        let html = page["body"].as_str().expect("channel");
        let (before, _) = html
            .split_once(">Then let them in first")
            .expect("last reply");
        before.rsplit_once("<span ").expect("preview text").1
    }
    let page = open(
        &files_json(&app_files()),
        "apps/tl/chat",
        r#"{"scenario":"a team's channels","width":390,"height":844}"#,
    );
    let h = handle(&page);
    let compact = preview(&page);
    assert!(
        compact.contains("--lines:2")
            && compact.contains("multiline")
            && !compact.contains("truncate"),
        "{compact}"
    );
    let wide: Json =
        serde_json::from_str(&tilolang_web::app_resize(h, 1280, 800)).expect("resized channel");
    assert!(preview(&wide).contains("truncate"), "{}", preview(&wide));
    assert!(tilolang_web::app_close(h));
}

#[test]
fn chat_compact_tools_send_formatting_to_the_draft() {
    let initial = open(
        &files_json(&app_files()),
        "apps/tl/chat",
        r#"{"scenario":"a team's channels","width":390,"height":844}"#,
    );
    let h = handle(&initial);
    let body = initial["body"].as_str().expect("channel");
    let tools = body
        .split_once("aria-label=\"Message tools\"")
        .expect("compact composer")
        .0;
    let key = tools
        .rsplit_once("data-k=\"")
        .expect("tools key")
        .1
        .split('"')
        .next()
        .expect("key");
    let cmd = serde_json::json!({"kind":"menu_toggle","key":key});
    let opened: Json =
        serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("tools");
    let bold = opened["body"]
        .as_str()
        .expect("channel")
        .split("<button ")
        .filter_map(|part| part.split_once("</button>").map(|(button, _)| button))
        .find(|tag| tag.contains("role=\"menuitem\"") && tag.contains(">Bold<"))
        .expect("Bold in the tools menu");
    let changed = fire(h, bold);
    assert!(
        changed["body"]
            .as_str()
            .expect("channel")
            .contains("data-rich-format=\"bold:")
    );
    assert!(tilolang_web::app_close(h));
}

#[test]
fn compact_browser_menu_opens_the_chosen_library_section() {
    let files = files_json(&app_files());
    for (locale, bookmarks, history, saved, visited) in [
        (
            "en-US",
            "Bookmarks",
            "History",
            "No bookmarks to show",
            "No visits to show",
        ),
        (
            "de-DE",
            "Lesezeichen",
            "Verlauf",
            "Hier werden keine Lesezeichen angezeigt",
            "Hier werden keine Besuche angezeigt",
        ),
    ] {
        for width in [390, 412] {
            for (command, destination, other) in
                [(bookmarks, saved, visited), (history, visited, saved)]
            {
                let options = serde_json::json!({
                    "width":width, "height":844, "scenario":"", "viewerId":"ada", "locale":locale
                });
                let page = open(&files, "apps/tl/browser", &options.to_string());
                let h = handle(&page);
                let html = page["body"].as_str().expect("browser page");
                assert!(!html.contains(destination));
                let header = html
                    .split_once(r#"<header class="w-nav-head">"#)
                    .and_then(|(_, rest)| rest.split_once("</header>"))
                    .expect("compact page header")
                    .0;
                let anchor = r#"<details class="w-overflow-menu">"#;
                assert_eq!(header.matches(anchor).count(), 1);
                let menu = header
                    .split_once(anchor)
                    .and_then(|(_, rest)| rest.split_once("</details>"))
                    .expect("the page's More menu")
                    .0;
                let label = format!("<span>{command}</span>");
                assert_eq!(
                    menu.matches(&label).count(),
                    1,
                    "{locale} {width} {command}"
                );
                let row = button_with_label(menu, &label);
                assert!(row.contains(r#"role="menuitem""#) && row.contains(r#"data-ev="choose""#));
                assert!(!row.contains(" disabled"));
                let opened = fire(h, row);
                let body = opened["body"].as_str().expect("library");
                assert!(body.contains(&format!(r#"<h1 class="w-nav-title">{command}</h1>"#)));
                assert!(body.contains(destination) && !body.contains(other));
                assert!(body.contains(r#"data-a="search""#));
                let calls = opened["pressed"].as_array().expect("library calls");
                let [call] = calls.as_slice() else {
                    panic!(
                        "expected only the section choice, got {} calls",
                        calls.len()
                    );
                };
                assert_eq!(call["action"], "open_library");
                let section = if command == history {
                    "history"
                } else {
                    "bookmarks"
                };
                assert_eq!(call["argument"]["section"], section);
                if command == bookmarks {
                    let mut shown = opened;
                    for (caption, choice, empty, absent) in [
                        (history, "history", visited, saved),
                        (bookmarks, "bookmarks", saved, visited),
                    ] {
                        let item = nav_item(&shown, caption);
                        assert!(!item.contains(" disabled"));
                        shown = fire(h, item);
                        let rendered = shown["body"].as_str().expect("Library section");
                        assert!(
                            rendered
                                .contains(&format!(r#"<h1 class="w-nav-title">{caption}</h1>"#))
                        );
                        assert!(rendered.contains(empty) && !rendered.contains(absent));
                        let calls = shown["pressed"].as_array().expect("section calls");
                        assert_eq!(calls.len(), 1);
                        assert_eq!(calls[0]["action"], "open_library");
                        assert_eq!(calls[0]["resource"], "tl:so.tilo.browser:root-hh26i3w2");
                        assert_eq!(calls[0]["argument"]["section"], choice);
                    }
                }
                assert!(tilolang_web::app_close(h));
            }
        }
    }
}

#[test]
fn browser_offers_recovery_only_for_the_locally_submitted_starting_address() {
    let files = files_json(&app_files());
    let opened = open(
        &files,
        "apps/tl/browser",
        r#"{"scenario":"","viewerId":"ada"}"#,
    );
    let h = handle(&opened);
    let body = opened["body"].as_str().expect("new page");
    assert!(!body.contains("<iframe"));
    assert!(!body.contains("data-copy-text"));
    let key = body
        .split("<input ")
        .filter_map(|input| input.split_once('>'))
        .find(|(attrs, _)| attrs.contains(r#"aria-label="Address and search""#))
        .and_then(|(attrs, _)| attrs.split_once("data-k=\""))
        .and_then(|(_, key)| key.split_once('"'))
        .expect("address field")
        .0;
    let act = |cmd: Json| {
        let answer: Json = serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string()))
            .expect("address response");
        assert_eq!(answer["ok"], true, "{}", answer["message"]);
        answer["body"].as_str().expect("updated page").to_owned()
    };
    let edit = |address: &str| act(serde_json::json!({"kind":"edit", "key":key, "text":address}));
    let submit = |address: &str| {
        act(serde_json::json!({
            "kind":"fire", "key":key, "level":"root", "event":"submit", "value":address
        }))
    };
    let first = "https://garden.example/seed?a=a&b=b#sky";
    assert!(!edit(first).contains("data-copy-text"));
    let shown = submit(first);
    let start = "https://garden.example/seed?a=a&amp;b=b#sky";
    assert!(shown.contains(&format!(r#"src="{start}""#)));
    assert!(shown.contains(r#"sandbox="allow-scripts allow-forms allow-popups""#));
    assert!(!shown.contains("allow-same-origin"));
    assert!(shown.contains(r#"aria-label="Starting address""#));
    assert!(shown.contains("Page blank?"));
    assert!(shown.contains("Embedded pages don’t add visits to this library."));
    assert!(shown.contains(&format!(r#"data-copy-text="{start}""#)));
    // The address and Copy can stay folded. Following the submitted address
    // in the outer browser must not require opening the disclosure first.
    let header = shown
        .split("<summary")
        .filter_map(|s| s.split_once("</summary>"))
        .find(|(summary, _)| summary.contains("Page blank?"))
        .expect("recovery while the help is folded")
        .0;
    let link = header
        .split("<a ")
        .filter_map(|s| s.split_once('>'))
        .find(|(attrs, _)| attrs.contains(&format!(r#"href="{start}""#)))
        .expect("visible link to the starting address")
        .0;
    assert!(link.contains(r#"target="_blank""#));
    assert!(link.contains(r#"rel="noopener noreferrer""#));
    assert_eq!(shown.matches(&format!(r#"href="{start}""#)).count(), 1);
    let next = "http://garden.example/beans";
    let draft = edit(next);
    assert!(draft.contains(r#"aria-label="Address and search""#));
    assert!(draft.contains(&format!(r#"data-copy-text="{start}""#)));
    assert!(draft.contains(&format!(r#"href="{start}""#)));
    let corrected = submit(next);
    assert!(corrected.contains(r#"data-copy-text="http://garden.example/beans""#));
    assert!(!corrected.contains(start));
    assert!(!corrected.contains("target=\"_blank\""));
    for rejected in ["file:///garden", "https://ada@garden.example", "https://"] {
        edit(rejected);
        let body = submit(rejected);
        assert!(!body.contains("<iframe"));
        assert!(!body.contains("data-copy-text"));
        assert!(!body.contains("target=\"_blank\""));
        assert!(!body.contains("Page blank?"));
    }
    assert!(tilolang_web::app_close(h));
}

#[test]
fn assistant_edits_a_note_in_place_and_returns_to_its_live_row() {
    let mut files = app_files();
    files.retain(|path, _| !path.starts_with("apps/tl/assistant/"));
    files.insert(
        "apps/tl/assistant/app.tl".into(),
        r#"app so.tilo.assistant "Assistant" ()
use so.tilo.chat as chat
use so.tilo.notes as notes
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    let id = "7dd61b4a-ea68-46fe-a13a-b54cd870fadc"
    if let step = invoked(id) {
        chat.result_rows(step.made, step)
    } else if let n = notes.notebook.notes.first() {
        ui.Text("Ref:{n.id()}")
    } else {
        ui.Text("Empty")
    }
}
scenario "A result" {
    invoke(notes.new_note(notes.notebook, "Release update", "The desktop preview moves to Friday."))
    root Root
}
"#
        .into(),
    );
    let opened: Json = serde_json::from_str(&tilolang_web::web_open_app(
        &files_json(&files),
        "apps/tl/assistant",
        r#"{"viewerId":"ada","scenario":"A result","width":390,"height":700}"#,
    ))
    .expect("assistant");
    let h = handle(&opened);
    let body = |reply: &Json| reply["body"].as_str().expect("rendered result").to_owned();
    let initial = body(&opened);
    let note = initial
        .split_once(">Ref:")
        .expect("note address")
        .1
        .split('<')
        .next()
        .expect("id");
    let turn = "7dd61b4a-ea68-46fe-a13a-b54cd870fadc";
    let address = format!("tl:so.tilo.notes:{note}");
    let records = serde_json::json!({(turn):{
        "id":turn,"person":"ada","status":"ended","action":"agents.agent:assistant#answer",
        "made":[address],"calls":[]
    }});
    let row = body(
        &serde_json::from_str(&tilolang_web::web_set_invocations(
            h,
            "w",
            &records.to_string(),
        ))
        .expect("result"),
    );
    let toggle = |html: &str, label: &str| {
        let tag = html
            .split('<')
            .find(|tag| tag.starts_with("button ") && tag.contains(label))
            .expect("inline action");
        body(&fire(h, tag))
    };
    assert!(row.contains(&address) && !row.contains("<textarea"));
    let editor = toggle(&row, "Show ");
    let height = editor
        .split_once("style=\"height:")
        .expect("bounded editor")
        .1
        .split_once("px;")
        .expect("logical pixels")
        .0
        .parse::<f64>()
        .expect("numeric height");
    assert!((height - 378.0).abs() < 0.01);
    let key = editor
        .split_once("<textarea class=\"w-input title\"")
        .expect("note title")
        .1
        .split_once("data-k=\"")
        .expect("binding")
        .1
        .split('"')
        .next()
        .expect("key");
    let edit = serde_json::json!({"kind":"edit","key":key,"text":"Launch notes"});
    let edited =
        body(&serde_json::from_str(&tilolang_web::web_act(h, &edit.to_string())).expect("edit"));
    let collapsed = toggle(&edited, "Collapse Launch notes");
    assert!(collapsed.contains(&address) && collapsed.contains(">Launch notes</span>"));
    assert!(!collapsed.contains("<textarea"));
    assert!(toggle(&collapsed, "Show Launch notes here").contains(">Launch notes</textarea>"));
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn assistant_answers_only_the_current_viewers_live_step() {
    let mut files = app_files();
    files.retain(|path, _| !path.starts_with("apps/tl/assistant/"));
    let id = "7dd61b4a-ea68-46fe-a13a-b54cd870fadc";
    files.insert(
        "apps/tl/assistant/app.tl".into(),
        r#"app so.tilo.assistant "Assistant" ()
use so.tilo.chat as chat
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    let id = "7dd61b4a-ea68-46fe-a13a-b54cd870fadc"
    if let step = invoked(id) {
        chat.turn_step(id, step, false)
    }
}
"#
        .into(),
    );
    let opened = open(
        &files_json(&files),
        "apps/tl/assistant",
        r#"{"viewerId":"ada"}"#,
    );
    assert_eq!(opened["ok"], true, "{}", opened["message"]);
    let h = handle(&opened);
    let send = |record: &Json| {
        let batch = serde_json::json!({(id):record});
        let result: Json = serde_json::from_str(&tilolang_web::web_set_invocations(
            h,
            "w",
            &batch.to_string(),
        ))
        .expect("response");
        assert_eq!(result["ok"], true, "{result}");
        result["body"].as_str().unwrap_or_default().to_owned()
    };
    let mut record = serde_json::json!({
        "id":id, "person":"ada", "status":"waiting", "action":"calendar#read",
        "asked":{
            "workspace":"w","workspaceName":"Studio","record":{"workspace":"w","record":id},
            "app":"calendar","action":"calendar#read","askedAtMs":9,
            "by":{"agent":{"id":"scout","name":"Scout"}},
            "offers":["approve","decline"],"words":"Check the release date?",
            "name":"Allow once","facts":[{"label":"Calendar","value":"Team schedule"}]
        }
    });
    let body = send(&record);
    assert!(body.contains("Team schedule"), "{}", page_text(&body));
    for (label, decision) in [("Allow once", "approve"), ("Deny", "decline")] {
        let tag = body
            .split_once(label)
            .expect("decision")
            .0
            .rsplit_once("<button")
            .expect("button")
            .1;
        let pressed = fire(h, tag);
        let call = &pressed["pressed"][0];
        assert_eq!(call["action"], "resolve", "{call}");
        assert_eq!(call["resource"], id);
        assert_eq!(call["workspace"], "w");
        assert_eq!(call["argument"]["resolution"], decision);
    }
    record["asked"]["offers"] = serde_json::json!(["decline"]);
    let body = send(&record);
    assert!(body.contains("Deny") && !body.contains("Allow once"));
    for (field, value) in [
        ("/person", serde_json::json!("bob")),
        ("/asked/record/workspace", serde_json::json!("other")),
        ("/asked/record/record", serde_json::json!("other")),
        ("/asked", Json::Null),
    ] {
        let mut invalid = record.clone();
        *invalid.pointer_mut(field).expect("field") = value;
        let hidden = send(&invalid);
        assert!(!hidden.contains("Deny") && !hidden.contains("Team schedule"));
        assert!(send(&record).contains("Deny"));
    }
    assert!(!send(&Json::Null).contains("Team schedule"));
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn a_task_marks_the_first_unread_comment_on_the_page() {
    let files = files_json(&app_files());
    let page = open(
        &files,
        "apps/tl/tasks",
        r#"{"scenario":"a discussion on a task","width":390,"height":740}"#,
    );
    let body = page["body"].as_str().expect("task");
    let label = tilo_ui_base::i18n::widget_format("conversation-new-messages", &[]);
    let (before, comments) = body
        .split_once("The supplier quotes")
        .expect("first comment");
    assert!(before.contains(r#"role="separator" data-tone="accent""#));
    assert!(!label.is_empty() && before.contains(&format!("<span>{label}</span>")));
    assert!(!comments.contains(&format!("<span>{label}</span>")));
    assert!(comments.contains("Add a comment"));
    tilolang_web::web_close_app(handle(&page));
}

#[test]
fn compact_tasks_names_each_board_entry() {
    let files = files_json(&app_files());
    for (locale, width) in [
        ("de-DE", 355),
        ("en-US", 355),
        ("de-DE", 390),
        ("en-US", 390),
    ] {
        let list = open(
            &files,
            "apps/tl/tasks",
            &serde_json::json!({"scenario":"a busy week","width":width,"height":740,"locale":locale}).to_string(),
        );
        let h = handle(&list);
        let tab = button_with_label(list["body"].as_str().expect("task list"), ">Board</span>");
        let board = fire(h, tab);
        let columns = board["body"]
            .as_str()
            .expect("board")
            .split(r#"<section class="w-board-col""#)
            .skip(1);
        let mut names = std::collections::BTreeSet::new();
        for column in columns {
            let (head, rest) = column.split_once("</header>").expect("column header");
            assert_eq!(head.matches(r#"class="w-icon "#).count(), 1);
            assert!(!rest.starts_with(r#"<div class="w-board-col-body"><span class="w-icon "#));
            let title = head
                .split_once(r#"class="w-board-title">"#)
                .expect("column heading")
                .1
                .split_once("</span>")
                .expect("heading text")
                .0;
            let entry = column
                .split_once(r#"class="w-board-col-foot""#)
                .expect("column footer")
                .1
                .split_once("<input ")
                .expect("entry")
                .1
                .split_once('>')
                .expect("input tag")
                .0;
            let label = if locale == "de-DE" {
                format!("Neue Aufgabe in „{title}“")
            } else {
                format!("New task in “{title}”")
            };
            assert!(
                entry.contains(&format!(r#"aria-label="{label}""#)),
                "{label}: {entry}"
            );
            assert!(entry.contains("data-submit"));
            names.insert(title);
        }
        assert_eq!(names.len(), 6);
        tilolang_web::web_close_app(h);
    }
}

#[test]
fn tasks_project_preview_checks_work_against_the_whole_project() {
    // The surrounding sidebar has its own list of the project's tasks.
    fn main_view(response: &Json) -> &str {
        response["body"]
            .as_str()
            .unwrap()
            .rsplit_once("<main ")
            .expect("active view")
            .1
    }
    let first = open(
        &files_json(&app_files()),
        "apps/tl/tasks",
        r#"{"scenario":"a project board","width":390,"height":844}"#,
    );
    let h = handle(&first);
    let project = main_view(&first);
    let page = fire(h, button_with_label(project, ">Page<"));
    let body = main_view(&page);
    assert!(body.contains("1/8"));
    assert!(!body.contains("Book the van"));
    let check = body
        .split("<input ")
        .filter_map(|node| node.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains(r#"aria-label="Measure the new bedroom""#))
        .expect("first task checkbox");
    let checked = fire(h, check);
    let preview = main_view(&checked);
    assert!(preview.contains("2/8"));
    assert!(preview.contains(r#"aria-valuenow="25""#));
    assert!(preview.find("Measure the new bedroom").unwrap() < preview.find("Ask Mia").unwrap());
    let list = fire(h, button_with_label(preview, "Show more tasks"));
    let all = main_view(&list);
    assert!(all.contains("Book the van"));
    assert!(all.contains("Give notice to the electricity company"));
    let folded = fire(h, button_with_label(all, "Show fewer tasks"));
    let short = main_view(&folded);
    assert!(!short.contains("Book the van"));
    assert!(short.contains("2/8"));
    let row = short
        .split('<')
        .find(|tag| tag.contains(r#"data-title="Measure the new bedroom""#))
        .expect("open checked task");
    let detail = fire(h, row);
    assert!(main_view(&detail).contains("Add notes"));
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn tasks_checks_a_subtask_in_place_and_updates_progress() {
    let files = files_json(&app_files());
    let first = open(
        &files,
        "apps/tl/tasks",
        r#"{"scenario":"a task's subtasks","width":320,"height":660}"#,
    );
    let h = handle(&first);
    let body = first["body"].as_str().expect("task");
    let outline = body
        .split("<input ")
        .filter_map(|tag| tag.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains(r#"aria-label="Outline""#))
        .expect("the Outline checkbox");
    assert!(outline.contains(" checked"));
    let ring = body
        .split('<')
        .find(|tag| tag.contains(r#"class="w-ring""#))
        .expect("subtask progress");
    assert!(ring.contains(r#"aria-label="Subtasks""#));
    assert!(ring.contains(r#"aria-valuenow="33""#));
    let next = fire(h, outline);
    let updated = next["body"].as_str().expect("updated task");
    assert!(updated.contains(r#"aria-valuenow="0""#));
    assert!(updated.contains("Collect the quotes from the beta testers"));
    tilolang_web::web_close_app(h);
}

#[test]
fn calculator_live_locale_keeps_the_draft() {
    use serde_json::json;
    fn key(tag: &str) -> &str {
        tag.split_once("data-k=\"")
            .expect("control key")
            .1
            .split('"')
            .next()
            .expect("key")
    }
    let page = open(
        &files_json(&app_files()),
        "apps/tl/calculator",
        r#"{"width":1280,"height":800,"locale":"en-US"}"#,
    );
    let h = handle(&page);
    let input = |page: &Json| {
        page.get("body")
            .and_then(Json::as_str)
            .expect("page")
            .split('<')
            .find(|tag| tag.contains("autofocus") && tag.contains("data-k="))
            .expect("calculation input")
            .to_owned()
    };
    let start = input(&page);
    assert!(start.contains("Type a calculation"));
    let cmd = json!({"kind":"edit","mode":"edit","key":key(&start),"text":"2+"});
    let edit: Json =
        serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("page response");
    assert!(input(&edit).contains("2+"));
    let original = button_with_label(
        edit.get("body").and_then(Json::as_str).expect("body"),
        ">=<",
    );
    for (locale, label, reason) in [
        (
            "de-DE",
            "Rechnung eingeben",
            "Der Ausdruck ist noch keine Zahl",
        ),
        (
            "en-US",
            "Type a calculation",
            "The expression is no number yet",
        ),
    ] {
        let changed: Json =
            serde_json::from_str(&tilolang_web::web_set_locale(h, locale)).expect("page response");
        let entry = input(&changed);
        let equals = button_with_label(
            changed
                .get("body")
                .and_then(Json::as_str)
                .expect("page response"),
            ">=<",
        );
        assert_eq!(key(&entry), key(&start));
        assert_eq!(key(equals), key(original));
        assert!(entry.contains(r#"value="2+""#), "{entry}");
        assert!(
            entry.contains(&format!(r#"placeholder="{label}""#)),
            "{entry}"
        );
        assert!(
            entry.contains(&format!(r#"aria-label="{label}""#)),
            "{entry}"
        );
        assert!(
            equals.contains(" disabled") && equals.contains(&format!(r#"title="{reason}""#)),
            "{equals}"
        );
    }
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn settings_keyboard_adjusts_repeat_and_restores_inherited_speed() {
    let page = open(
        &files_json(&app_files()),
        "apps/tl/settings",
        r#"{"width":390,"height":844}"#,
    );
    let h = handle(&page);
    let input = serde_json::json!({
        "pointer_speed":0.65, "mouse_pointer_speed":0.7, "touchpad_pointer_speed":null,
        "key_repeat":0.5,"key_repeat_delay_ms":275,"key_repeat_rate_hz":37
    });
    tilolang_web::app_set_reading(h, "settings/input", &input.to_string());
    let nav: Json = serde_json::from_str(&tilolang_web::app_set_reading(
        h,
        "devices/{device}/settings/input",
        "{}",
    ))
    .unwrap();
    let keyboard = fire(
        h,
        button_with_label(nav["body"].as_str().unwrap(), ">Keyboard and pointing<"),
    );
    let body = keyboard["body"].as_str().unwrap();
    assert!(body.contains("After 275 ms, 37 repeats per second"));
    let slide = |label: &str, initial: &str| {
        let tag = body
            .split("<input type=\"range\"")
            .filter_map(|s| s.split_once('>'))
            .find(|(s, _)| s.contains(&format!("aria-label=\"{label}\"")))
            .expect("speed control")
            .0;
        assert!(tag.contains(&format!("value=\"{initial}\"")), "{tag}");
        let key = tag
            .split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let cmd = serde_json::json!({"kind":"fire","key":key,"event":"change","value":0.8});
        let reply: Json =
            serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).unwrap();
        reply["pressed"][0].clone()
    };
    let repeat = slide("Key repeat", "0.5");
    assert_eq!(repeat["action"], "set-key-repeat", "{repeat}");
    assert_eq!(repeat["argument"]["rate"], 0.8);
    let touchpad = slide("Touchpad speed", "0.65");
    assert_eq!(
        touchpad["action"], "set-touchpad-pointer-speed",
        "{touchpad}"
    );
    assert_eq!(touchpad["argument"]["value"], 0.8);
    let reset = fire(
        h,
        button_with_label(body, "aria-label=\"Use pointer speed for the mouse\""),
    );
    let mouse = &reset["pressed"][0];
    assert_eq!(mouse["action"], "set-mouse-pointer-speed", "{mouse}");
    assert_eq!(mouse["argument"], serde_json::json!({"value":null}));
    assert!(tilolang_web::web_close_app(h));
}

#[test]
fn settings_text_size_keeps_the_native_range_and_readout_in_step() {
    let a: Json = serde_json::from_str(&tilolang_web::web_open_app(
        &files_json(&app_files()),
        "apps/tl/settings",
        r#"{"width":1280,"height":800,"locale":"de-DE"}"#,
    ))
    .unwrap();
    let h = handle(&a);
    let read = |value: f64| -> Json {
        let data = serde_json::json!({"text_scale": value, "ui_scale": 1.0});
        serde_json::from_str(&tilolang_web::web_set_reading(
            h,
            "settings/appearance",
            &data.to_string(),
        ))
        .unwrap()
    };
    let initial = read(1.0);
    let nav = button_with_label(initial["body"].as_str().unwrap(), ">Erscheinungsbild<");
    let key = nav
        .split_once("data-k=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let act = |cmd: Json| -> Json {
        serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).unwrap()
    };
    let pane = act(serde_json::json!({"kind":"fire","event":"select","level":"root","key":key}));
    let slider = |page: &Json| {
        page["body"]
            .as_str()
            .unwrap()
            .split("<input type=\"range\"")
            .skip(1)
            .filter_map(|s| s.split_once("</div>"))
            .find(|(s, _)| s.contains("aria-label=\"Textgröße\""))
            .expect("Textgröße")
            .0
            .to_owned()
    };
    let tag = slider(&pane);
    let key = tag
        .split_once("data-k=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let mut ids = Vec::new();
    for text in ["1.05", "1.1", "1.6", "0.8"] {
        let reply = act(serde_json::json!({"kind":"edit","level":"root","key":key,"text":text}));
        let control = slider(&reply);
        assert!(control.contains(&format!("value=\"{text}\"")), "{control}");
        assert!(control.contains(&format!("aria-valuetext=\"{text}\"")));
        assert!(control.contains(&format!(">{text}</span>")));
        let calls = reply["pressed"].as_array().unwrap();
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(call["app"], "so.tilo.settings.sections");
        assert_eq!(call["resource"], "settings/appearance");
        assert_eq!(call["action"], "set-text-scale");
        assert_eq!(call["argument"]["value"], text.parse::<f64>().unwrap());
        let id = call["call_id"].as_str().unwrap().to_owned();
        assert!(!ids.contains(&id));
        ids.push(id);
    }
    for id in ids {
        let reply: Json = serde_json::from_str(&tilolang_web::web_answer_call(
            h,
            &id,
            r#"{"ok":true,"output":null}"#,
        ))
        .unwrap();
        assert_eq!(reply["ok"], true);
    }
    assert!(slider(&read(1.1)).contains("value=\"1.1\""));
    assert!(tilolang_web::web_close_app(h));
}

fn calculator_body(r: &Json) -> &str {
    r.get("body")
        .and_then(Json::as_str)
        .expect("Calculator page")
}

fn calculator_calls(r: &Json) -> &[Json] {
    r.get("pressed")
        .and_then(Json::as_array)
        .expect("workspace calls")
}

fn calculator_earlier_results(h: u32, key: &str, receiver: &str, act: &impl Fn(Json) -> Json) {
    use serde_json::json;

    let next = act(json!({"kind":"edit","mode":"edit","key":key,"text":"17*4"}));
    let second = fire(h, button_with_label(calculator_body(&next), ">=<"));
    let [request]: &[Json; 1] = calculator_calls(&second)
        .try_into()
        .expect("one Equals request");
    assert_eq!(
        request.get("resource").and_then(Json::as_str),
        Some(receiver)
    );
    assert_eq!(
        request.get("action").and_then(Json::as_str),
        Some("calculate")
    );
    assert_eq!(receiver, "tl:so.tilo.calculator:root-4ny5ora6");
    assert!(
        request
            .get("invocation")
            .and_then(Json::as_str)
            .is_some_and(|id| !id.is_empty())
    );
    assert_eq!(request.get("opens").and_then(Json::as_bool), Some(false));
    assert!(
        ["app", "provider", "call_id"]
            .iter()
            .all(|k| request.get(*k).is_none())
    );
    assert_eq!(
        request
            .get("argument")
            .and_then(|arg| arg.get("expr"))
            .and_then(Json::as_str),
        Some("17*4")
    );
    let hydrated: Json =
        serde_json::from_str(&tilolang_web::web_hydrate(h, "[]")).expect("hydrated Calculator");
    // Non-opening presentation may leave the page unchanged. Use only the
    // real current receiver, without inventing a remote calculation ID.
    let empty = act(json!({"kind":"show_made","resources":[],"opens":false}));
    let shown = act(json!({"kind":"show_made","resources":[receiver],"opens":false}));
    assert!(calculator_calls(&empty).is_empty());
    assert!(calculator_calls(&shown).is_empty());
    for page in [&second, &hydrated, &empty, &shown] {
        let earlier = calculator_body(page)
            .split_once("Earlier")
            .expect("Earlier")
            .1;
        assert!(earlier.contains("13*3"), "prior expression");
        assert!(earlier.contains("17*4"), "next expression");
    }
}

#[test]
fn calculator_workspace_actions() {
    use serde_json::json;
    fn field<'a>(page: &'a str, label: &str) -> &'a str {
        page.split('<')
            .find(|tag| tag.contains(&format!("aria-label=\"{label}\"")) && tag.contains("data-k="))
            .expect("Calculator field")
    }
    fn attr<'a>(tag: &'a str, name: &str) -> &'a str {
        tag.split_once(&format!("{name}=\""))
            .unwrap_or_else(|| panic!("missing {name} on {tag}"))
            .1
            .split_once('"')
            .expect("attribute close")
            .0
    }
    let files = files_json(&app_files());
    let start = open(
        &files,
        "apps/tl/calculator",
        r#"{"width":1280,"height":800}"#,
    );
    let h = handle(&start);
    let act = |cmd: Json| {
        let reply: Json =
            serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("reply");
        assert_eq!(reply.get("ok"), Some(&json!(true)));
        reply
    };
    let tag = field(calculator_body(&start), "Type a calculation");
    let key = attr(tag, "data-k");
    let receiver = format!("tl:so.tilo.calculator:{}", attr(tag, "data-record"));
    let typed = act(json!({"kind":"edit","mode":"edit","key":key,"text":"13*3"}));
    assert!(calculator_calls(&typed).is_empty());
    let result = field(calculator_body(&typed), "Result");
    assert!(
        result.ends_with(">39") || result.contains("value=\"39\""),
        "{result}"
    );
    let sent = act(json!({"kind":"fire","event":"submit","key":key,"value":"13*3"}));
    let [call] = calculator_calls(&sent) else {
        panic!("one history request")
    };
    assert_eq!(call.get("resource"), Some(&json!(receiver)));
    assert_eq!(call.get("action"), Some(&json!("calculate")));
    assert_eq!(
        call.get("argument"),
        Some(&json!({"expr":"13*3","in_degrees":false,"answer":0.0,"memory":0.0}))
    );
    calculator_earlier_results(h, key, &receiver, &act);
    let cleared = calculator_key_states(h, key, &receiver, act);
    let mut page = fire(h, button_with_label(calculator_body(&cleared), ">Convert<"));
    assert!(calculator_calls(&page).is_empty());
    for (name, value) in [("Amount", "2.8"), ("From", "km"), ("To", "mi")] {
        let tag = field(calculator_body(&page), name);
        let key = attr(tag, "data-k");
        if name != "Amount" {
            let r = act(json!({"kind":"fire","event":attr(tag,"data-ev"),"key":key,"value":value}));
            assert!(calculator_calls(&r).is_empty());
        }
        page = act(json!({"kind":"edit","mode":"edit","key":key,"text":value}));
        assert!(calculator_calls(&page).is_empty());
    }
    assert!(calculator_body(&page).contains("2.8 km = 1.73984 mi"));
    assert!(tilolang_web::web_close_app(h));
    let german = open(
        &files,
        "apps/tl/calculator",
        r#"{"width":1280,"height":800,"locale":"de-DE"}"#,
    );
    let h = handle(&german);
    let act = |cmd: Json| {
        let reply: Json =
            serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).expect("reply");
        assert_eq!(reply.get("ok"), Some(&json!(true)));
        reply
    };

    let input = field(calculator_body(&german), "Rechnung eingeben");
    let key = attr(input, "data-k");
    assert!(input.contains("autofocus"));
    for (expr, ready) in [("2+", false), ("2+3", true), ("0", true)] {
        let preview = act(json!({"kind":"edit","mode":"edit","key":key,"text":expr}));
        assert_eq!(
            attr(
                field(calculator_body(&preview), "Rechnung eingeben"),
                "data-k"
            ),
            key
        );
        assert!(calculator_calls(&preview).is_empty());
        let equals = button_with_label(calculator_body(&preview), ">=<");
        assert_eq!(equals.contains(" disabled"), !ready);
        if ready {
            assert!(!equals.contains(" title="), "{equals}");
        } else {
            assert_eq!(attr(equals, "title"), "Der Ausdruck ist noch keine Zahl");
        }
    }
    assert!(tilolang_web::web_close_app(h));
}

fn calculator_key_states(h: u32, key: &str, receiver: &str, act: impl Fn(Json) -> Json) -> Json {
    use serde_json::json;
    // Previewing needs no receiver. Only a ready press requests a history entry.
    for (expr, ready) in [
        ("7", true),
        ("2×(", false),
        ("0", true),
        ("1,5", false),
        ("1.5", true),
        ("2×(12+7)+", false),
        ("2×(12+7)+5", true),
    ] {
        let preview = act(json!({"kind":"edit","mode":"edit","key":key,"text":expr}));
        assert!(calculator_calls(&preview).is_empty());
        for label in ["=", "M+", "M−"] {
            let tag = button_with_label(calculator_body(&preview), &format!(">{label}<"));
            assert_eq!(tag.contains(" disabled"), !ready, "{expr}: {tag}");
            assert_eq!(
                tag.contains("The expression is no number yet"),
                !ready,
                "{expr}: {tag}"
            );
        }
        if expr == "2×(12+7)+5" {
            let result = calculator_body(&preview)
                .split('<')
                .find(|tag| tag.contains("aria-label=\"Result\""))
                .expect("result field");
            assert!(result.ends_with(">43") || result.contains("value=\"43\""));
            let pressed = fire(h, button_with_label(calculator_body(&preview), ">=<"));
            let requests = calculator_calls(&pressed);
            assert_eq!(requests.len(), 1, "one history request from Equals");
            let request = requests.first().expect("history request");
            assert_eq!(request.get("resource"), Some(&json!(receiver)));
            assert_eq!(request.get("action"), Some(&json!("calculate")));
            assert_eq!(request.pointer("/argument/expr"), Some(&json!(expr)));
        }
    }
    let number = act(json!({"kind":"edit","mode":"edit","key":key,"text":"7"}));
    let added = fire(h, button_with_label(calculator_body(&number), ">M+<"));
    let cleared = fire(h, button_with_label(calculator_body(&added), ">MC<"));
    for (page, empty) in [(&number, true), (&added, false), (&cleared, true)] {
        assert!(calculator_calls(page).is_empty());
        assert_eq!(calculator_body(page).contains(">M 7<"), !empty);
        for label in [">MR<", ">MC<"] {
            let tag = button_with_label(calculator_body(page), label);
            assert_eq!(tag.contains(" disabled"), empty, "{tag}");
            assert_eq!(
                tag.contains("title=\"The calculator remembers nothing yet\""),
                empty,
                "{tag}"
            );
        }
    }
    cleared
}

#[test]
fn settings_accent_names_follow_the_painted_choices() {
    let files = files_json(&app_files());
    for (locale, page, names) in [
        (
            "en-US",
            ">Appearance<",
            "Red|Orange|Amber|Olive|Green|Teal|Cyan|Sky blue|Blue|Violet|Magenta|Pink",
        ),
        (
            "de-DE",
            ">Erscheinungsbild<",
            "Rot|Orange|Bernstein|Olivgrün|Grün|Türkis|Cyan|Himmelblau|Blau|Violett|Magenta|Rosa",
        ),
    ] {
        for width in [355, 1280] {
            let options = serde_json::json!({"width":width,"height":800,"locale":locale});
            let app: Json = serde_json::from_str(&tilolang_web::web_open_app(
                &files,
                "apps/tl/settings",
                &options.to_string(),
            ))
            .unwrap();
            let h = handle(&app);
            let initial: Json = serde_json::from_str(&tilolang_web::web_set_reading(
                h,
                "settings/appearance",
                r#"{"text_scale":1.0,"ui_scale":1.0}"#,
            ))
            .unwrap();
            let nav = button_with_label(initial["body"].as_str().unwrap(), page);
            let key = nav
                .split_once("data-k=\"")
                .unwrap()
                .1
                .split('"')
                .next()
                .unwrap();
            let cmd = serde_json::json!({"kind":"fire","event":"select","level":"root","key":key});
            let pane: Json =
                serde_json::from_str(&tilolang_web::web_act(h, &cmd.to_string())).unwrap();
            let body = pane["body"].as_str().unwrap();
            let choices: Vec<_> = body
                .split("<button ")
                .filter_map(|s| s.split_once('>'))
                .map(|(tag, _)| tag)
                .filter(|tag| tag.contains("class=\"w-swatch"))
                .collect();
            assert_eq!(choices.len(), 12, "{locale} {width}");
            for (i, (tag, name)) in choices.iter().zip(names.split('|')).enumerate() {
                assert!(
                    tag.contains(&format!("title=\"{name}\" aria-label=\"{name}\"")),
                    "{locale} {width} {tag}"
                );
                assert!(tag.contains(&format!("data-val=\"{i}\"")));
            }
            assert!(tilolang_web::web_close_app(h));
        }
    }
}

#[test]
fn desktop_editor_previews_the_same_artwork_as_the_dock() {
    fn artwork(element: &str) -> &str {
        element
            .split_once(r#"<svg class="tile-mark""#)
            .expect("tile")
            .1
            .split_once("</svg>")
            .expect("tile end")
            .0
    }
    let page = open(
        &files_json(&app_files()),
        "apps/tl/shell",
        r#"{"scenario":"previewing live dock tiles","width":1280,"height":800}"#,
    );
    let shell = handle(&page);
    let body = page["body"].as_str().expect("desktop");
    for name in ["Calendar", "Clocks", "Files"] {
        let dock = body
            .split("<button ")
            .filter_map(|tag| tag.split_once("</button>"))
            .map(|(button, _)| button)
            .find(|button| button.contains(&format!(r#"aria-label="{name}""#)))
            .expect("dock button");
        let picker = body
            .split(r#"<section class="w-card"#)
            .filter_map(|tag| tag.split_once("</section>"))
            .map(|(card, _)| card)
            .find(|card| card.contains(&format!(r#"aria-label="{name}""#)))
            .expect("shortcut card");
        assert_eq!(artwork(picker), artwork(dock), "{name}");
    }
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn desktop_editor_toggles_several_shortcuts_without_leaving_the_picker() {
    let mut page = open(
        &files_json(&app_files()),
        "apps/tl/shell",
        r#"{"scenario":"choosing dock shortcuts","width":390,"height":844}"#,
    );
    let shell = handle(&page);
    let tile = |page: &Json, name: &str| {
        let label = format!(r#"aria-label="{name}""#);
        page["body"]
            .as_str()
            .expect("desktop")
            .split('<')
            .find(|tag| tag.contains("w-card") && tag.contains(&label))
            .unwrap_or_else(|| panic!("missing {name}"))
            .to_owned()
    };
    for (name, added) in [
        ("Chat", true),
        ("Tasks", false),
        ("Launcher", false),
        ("Launcher", true),
        ("Settings", true),
    ] {
        let before = tile(&page, name);
        assert_ne!(before.contains("w-card selected"), added);
        page = fire(shell, &before);
        let after = tile(&page, name);
        assert_eq!(after.contains("w-card selected"), added);
        assert!(after.contains(r#"role="button""#), "{after}");
        assert!(
            after.contains(&format!(r#"aria-pressed="{added}""#)),
            "{after}"
        );
        let body = page["body"].as_str().unwrap();
        assert_eq!(
            body.contains(&format!(r#"data-title="{name}""#)),
            added,
            "{name}"
        );
    }
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn desktop_editor_filters_by_app_key_and_keeps_the_pinned_tile_when_cleared() {
    let page = open(
        &files_json(&app_files()),
        "apps/tl/shell",
        r#"{"scenario":"filtering dock shortcuts","width":390,"height":844}"#,
    );
    let shell = handle(&page);
    let key = page["body"]
        .as_str()
        .unwrap()
        .split('<')
        .find(|tag| tag.contains("Filter apps") && tag.contains("data-k="))
        .expect("app filter")
        .split_once("data-k=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let command = serde_json::json!({"kind":"edit","mode":"edit","key":key,"text":"TILO.WRITER"});
    let filtered: Json =
        serde_json::from_str(&tilolang_web::web_act(shell, &command.to_string())).unwrap();
    let body = filtered["body"].as_str().unwrap();
    assert!(!body.contains(r#"aria-label="Calendar""#));
    let writer = body
        .split('<')
        .find(|tag| tag.contains("w-card") && tag.contains(r#"aria-label="Writer""#))
        .expect("matching app");
    let pinned = fire(shell, writer);
    let restored = fire(
        shell,
        button_with_label(pinned["body"].as_str().unwrap(), "Clear filter"),
    );
    let body = restored["body"].as_str().unwrap();
    assert!(body.contains(r#"aria-label="Calendar""#));
    assert!(body.contains(r#"data-title="Writer""#));
    assert!(tilolang_web::app_close(shell));
}

#[test]
fn assistant_picker_binds_the_recipient_and_consumes_each_choice_once() {
    let app = open(
        &files_json(&app_files()),
        "apps/tl/assistant",
        r#"{"scenario":"a connected assistant","viewerId":"ada","viewerName":"Ada","width":390,"height":844}"#,
    );
    let h = handle(&app);
    let button = button_with_label(app["body"].as_str().unwrap(), "Attach files");
    let key = button
        .split_once("data-k=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let choose = || {
        let cmd = serde_json::json!({"kind":"fire","event":"press","key":key});
        let response: Json =
            serde_json::from_str(&tilolang_web::web_gesture(h, &cmd.to_string())).unwrap();
        assert_eq!(response["picker"]["multiple"], true);
        assert!(response["pressed"].is_null());
        response["picker"]["id"].clone()
    };
    let answer = |id: &Json, files: Json| {
        let cmd = serde_json::json!({"kind":"chosen-files","id":id, "files":files});
        serde_json::from_str::<Json>(&tilolang_web::web_act(h, &cmd.to_string())).unwrap()
    };
    let cancelled = choose();
    assert_eq!(
        answer(&cancelled, serde_json::json!([]))["pressed"],
        serde_json::json!([])
    );
    let id = choose();
    let files = serde_json::json!([{"name":"Report.txt","media":"","size":32,"hash":"a".repeat(64),"path":"/private"}]);
    assert_eq!(answer(&cancelled, files.clone())["ok"], false);
    let reply = answer(&id, files.clone());
    let calls = reply["pressed"].as_array().unwrap();
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert!(
        call["resource"]
            .as_str()
            .unwrap()
            .starts_with("tl:so.tilo.chat:")
    );
    assert_eq!(call["action"], "attach_to_person");
    assert_eq!(call["argument"]["who"]["agent"]["person"], "ada");
    let file = &call["argument"]["files"][0]["file"];
    assert_eq!(file["media"], "text/plain");
    assert_eq!(file["hash"], files[0]["hash"]);
    assert_eq!(file["path"], "");
    assert_eq!(answer(&id, files)["ok"], false);
    assert!(tilolang_web::web_close_app(h));
}
