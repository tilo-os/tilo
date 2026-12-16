//! Captures of the window bar's find, in both themes: what it shows with matches, with none, its
//! options open, opened to replace, stepped on, and over a list its app narrows in place. The
//! scenarios are staged in the shell's own package by the instance that sends its desktop to the
//! window, and the find each window's app answered is what its record holds, as the shell's other
//! tests read them.

#![cfg(target_os = "linux")]

use serde_json::{Value as Json, json};

use crate::shell_staged::StagedWindow;

const SIZE: (u32, u32) = (1280, 800);

/// What the window's app answers its find with: `current` of `total`, acting on `acts_on`.
fn answered(query: &str, current: i64, total: i64, acts_on: &str) -> Json {
    json!({
        "query": query,
        "options": { "case": false, "whole": false },
        "acts_on": acts_on,
        "current": current,
        "total": total,
        "replaces": acts_on == "document",
        "regex": false,
        "hex": false,
        "matches": [],
    })
}

/// What the window's app answered for the scenario `scenario`, as its own find would.
fn answer_of(scenario: &str) -> Json {
    match scenario {
        "a window found nothing" => answered("Zebra", 0, 0, "document"),
        "a list found in" => answered("plan", 12, 40, "list"),
        _ => answered("Ship", 2, 5, "document"),
    }
}

/// The directory a capture is written to: the one the check names (`TILO_WINDOW_FIND_SHOTS`), or
/// else beside the test's built binary, as the other shots are, since a source tree read from a
/// test may be read-only.
fn captures() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("TILO_WINDOW_FIND_SHOTS") {
        return std::path::PathBuf::from(dir);
    }
    std::env::current_exe()
        .expect("the test's binary")
        .parent()
        .expect("its directory")
        .parent()
        .expect("the profile's directory")
        .parent()
        .expect("the build's directory")
        .join("window-find-shot")
}

/// The shell staged as `scenario`, the window whose find address starts with `only` answered with
/// `state`, in the dark theme at rest.
fn staged_as(scenario: &str, only: &str, state: Json) -> StagedWindow {
    let mut dark = tilo_ui_base::Theme::dark();
    dark.reduce_motion = true;
    StagedWindow::staged_found(scenario, SIZE, dark, only, state)
}

/// The shell staged as `scenario`, its window's find answered as that scenario's app answers it.
fn staged(scenario: &str) -> StagedWindow {
    let only = match scenario {
        "a list found in" => "tl:so.tilo.tasks:root",
        _ => "notes:note-3",
    };
    staged_as(scenario, only, answer_of(scenario))
}

/// `shell` drawn in the dark theme it was staged in and again in the light one, saved as
/// `{name}-dark.png` and `{name}-light.png` beside the build.
fn capture(shell: &mut StagedWindow, name: &str) {
    let out = captures();
    std::fs::create_dir_all(&out).expect("the captures' directory");
    shell
        .harness
        .render_png(&out.join(format!("{name}-dark.png")));
    let mut light = tilo_ui_base::Theme::light();
    light.reduce_motion = true;
    shell
        .harness
        .relayout_themed(SIZE, light)
        .expect("the light frame");
    shell.exchange();
    shell
        .harness
        .render_png(&out.join(format!("{name}-light.png")));
    for theme in ["dark", "light"] {
        let path = out.join(format!("{name}-{theme}.png"));
        assert!(
            std::fs::metadata(&path).is_ok_and(|held| held.len() > 0),
            "the {theme} capture is written: {}",
            path.display()
        );
    }
}

/// A find with matches: the field holds the query, the bar says the match it stands on of how
/// many the note's app found.
#[test]
fn a_find_with_matches_in_both_themes() {
    let mut shell = staged("a window found in");
    assert!(
        shell.harness.a11y_node_named("2 of 5").is_some(),
        "the bar shows the match of how many"
    );
    capture(&mut shell, "window-find-matches");
}

/// A find stepped on: the second match of five current became the third.
#[test]
fn a_find_stepped_on_in_both_themes() {
    let mut shell = staged_as(
        "a window found in",
        "notes:note-3",
        answered("Ship", 3, 5, "document"),
    );
    assert!(
        shell.harness.a11y_node_named("3 of 5").is_some(),
        "the bar shows the match the window stepped to"
    );
    capture(&mut shell, "window-find-stepped");
}

/// A find that found nothing: the bar says so where the count stands.
#[test]
fn a_find_that_found_nothing_in_both_themes() {
    let mut shell = staged("a window found nothing");
    assert!(
        shell.harness.a11y_node_named("No matches").is_some(),
        "the bar says nothing matched"
    );
    capture(&mut shell, "window-find-none");
}

/// The find's options open under its button, checked as the app runs its find, with the
/// replacement beside them where the content allows it.
#[test]
fn a_finds_options_open_in_both_themes() {
    let mut shell = staged("a window found in");
    // The options button, pressed where it stands: the window's composed tree is the app window's,
    // so its bar's controls are reached by what assistive technology reads of them.
    let id = shell
        .harness
        .a11y_node_named("Find options")
        .expect("the options button");
    let bounds = shell
        .harness
        .a11y_nodes()
        .into_iter()
        .find(|(node, _)| *node == id)
        .and_then(|(_, node)| node.bounds())
        .expect("the button stands on the window");
    let center = (bounds.x0.midpoint(bounds.x1), bounds.y0.midpoint(bounds.y1));
    shell.harness.click_at(center.0, center.1);
    shell.exchange();
    for item in ["Match case", "Whole word"] {
        assert!(
            shell.harness.a11y_node_named(item).is_some(),
            "the menu offers {item}"
        );
    }
    assert!(
        shell
            .harness
            .a11y_node_named("Regular expression")
            .is_none(),
        "an app whose find runs no expression offers none"
    );
    capture(&mut shell, "window-find-options");
}

/// A find opened to replace: the replacement holds the keyboard beside the query, with Replace and
/// Replace all.
#[test]
fn a_find_opened_to_replace_in_both_themes() {
    let mut shell = staged("a window replacing");
    for part in ["Replace with", "Replace", "Replace all"] {
        assert!(
            shell.harness.a11y_node_named(part).is_some(),
            "the find offers {part}"
        );
    }
    capture(&mut shell, "window-find-replace");
}

/// A list's find narrows it in place: how many rows are left of how many it listed, and nothing
/// to step.
#[test]
fn a_lists_find_in_place_in_both_themes() {
    let mut shell = staged("a list found in");
    assert!(
        shell.harness.a11y_node_named("12 of 40").is_some(),
        "the narrowed list says how many it left"
    );
    assert!(
        shell.harness.a11y_node_named("Next match").is_none(),
        "a list has no match to step"
    );
    capture(&mut shell, "window-find-list");
}
