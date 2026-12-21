//! Captures of the shell on two displays, in both themes: the display in use draws its own
//! strip's window and the whole bar, and the other display draws its own strip's window and the
//! compact bar, which carries no bell. The scenarios stage the display each part reads
//! (`device.screen`), so the captures show what a person sees on each screen, and the tree holds
//! each part to drawing one window.

#![cfg(target_os = "linux")]

use crate::fixtures::texts_walked as texts;
use crate::shell_staged::StagedWindow;

/// The display in use, whose strip holds one window and whose bar carries the bell.
const IN_USE: &str = "two displays, the one in use";
/// The other display, whose strip holds one window and whose bar is the compact one.
const OTHER: &str = "two displays, the other one";

/// The session keeps the other workspaces' windows in its reading for the
/// overview. A maximized window must give up its well on a workspace switch
/// and still be maximized when the person comes back.
#[test]
fn switching_workspaces_hides_the_maximized_window_until_its_workspace_returns() {
    use crate::shell_staged::{Called, SHELL, ada, desktop, load};
    use tilo_desktop_model::reading::{
        LayoutPlaceReading, LayoutReading, LayoutRowReading, LayoutStripReading,
        LayoutWorkspaceReading,
    };
    use tilolang_runtime::Value;
    use tilolang_tilo::shell::LayoutWriter;

    let host = tilolang_tilo::host::Host::new(ada(), || None).unwrap();
    load(&host, &Called::default());
    host.root_of(SHELL).unwrap();
    let waker: tilolang_tilo::background::Waker = std::sync::Arc::new(|| {});
    let cx = tilolang_tilo::origin::OriginCx {
        host: &host,
        app: SHELL,
        waker: &waker,
        now: "2026-01-01T00:00:00Z".to_owned(),
    };
    let mut writer = LayoutWriter::default();
    let mut layout = LayoutReading::default();
    for (workspace, row) in [("home", "1"), ("studio", "2")] {
        layout.workspaces.push(LayoutWorkspaceReading {
            key: workspace.into(),
            name: workspace.into(),
            ..Default::default()
        });
        layout.rows.push(LayoutRowReading {
            key: row.into(),
            workspace: workspace.into(),
            current: true,
            ..Default::default()
        });
    }
    for (row, group, place, name) in [
        (0, "11", "101", "Article"),
        (0, "12", "102", "Calendar"),
        (1, "21", "201", "Field notes"),
    ] {
        layout.strips.push(LayoutStripReading {
            key: group.into(),
            workspace: layout.rows[row].workspace.clone(),
            row: layout.rows[row].key.clone(),
            active: place.into(),
            width: 667,
            maximized: group == "11",
            placed: true,
            canvas_width: 400,
            canvas_height: 300,
            ..Default::default()
        });
        layout.places.push(LayoutPlaceReading {
            key: place.into(),
            strip: group.into(),
            name: name.into(),
            ..Default::default()
        });
    }
    let mut shell = desktop(&host);
    for (index, front, expected) in [(0, "11", "101"), (1, "21", "201"), (0, "11", "101")] {
        layout.front = front.into();
        for (i, workspace) in layout.workspaces.iter_mut().enumerate() {
            workspace.current = i == index;
            layout.rows[i].shown_on = if workspace.current { vec![0] } else { vec![] };
        }
        assert!(writer.write(&cx, &layout));
        shell.poll_patches().unwrap();
        let wells = shell.tree().of_kind("ui.WindowWell");
        let places: Vec<_> = wells.iter().map(|well| well.props.get("place")).collect();
        assert_eq!(places, [Some(&Value::text(expected))], "front {front}");
        if index == 1 {
            // The desktop also has to choose the correct first place when
            // no window has keyboard focus yet.
            layout.front.clear();
            assert!(writer.write(&cx, &layout));
            check_placed_windows(&host, expected);
        }
    }
}

fn check_placed_windows(host: &tilolang_tilo::host::Host, expected: &str) {
    use crate::shell_staged::{SHELL, ada};
    use tilolang_runtime::{Space, Value};

    let meta = &host.package(SHELL).unwrap().meta;
    let layout = host
        .root_resource(SHELL, &crate::fixtures::type_id(meta, "Layout"))
        .unwrap();
    for (style, width) in [
        ("desktop", 80.0),
        ("desktop", 24.0),
        ("frames", 80.0),
        ("frameless", 80.0),
    ] {
        let view = meta.views.iter().find(|view| view.name == style).unwrap();
        let mut window = host
            .runtime()
            .open_view(&ada(), &view.id, vec![Value::resource(&layout)])
            .unwrap();
        window.set_space("", Space::from_rem(width, 50.0));
        window.poll_patches().unwrap();
        let wells = window.tree().of_kind("ui.WindowWell");
        let places: Vec<_> = wells.iter().map(|well| well.props.get("place")).collect();
        assert_eq!(
            places,
            [Some(&Value::text(expected))],
            "{style} at {width} rem"
        );
    }
}

/// The directory a capture is written to: the one the check names (`TILO_SHELL_DISPLAY_SHOTS`), or
/// else beside the test's built binary, as the other shots are, since a source tree read from a
/// test may be read-only.
fn captures() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("TILO_SHELL_DISPLAY_SHOTS") {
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
        .join("shell-displays-shot")
}

/// The shell on two displays, each part drawn on its own display and saved in both themes: one
/// window per part, and the whole bar's bell only on the display in use.
#[test]
fn two_displays_in_both_themes() {
    for (scenario, name, whole_bar) in [(IN_USE, "in-use", true), (OTHER, "other", false)] {
        let mut dark = tilo_ui_base::Theme::dark();
        dark.reduce_motion = true;
        let mut shell = StagedWindow::staged(scenario, (1280, 800), dark);
        let tree = shell.instance.root_tree().expect("the window's tree");
        let windows = tree.of_kind("ui.WindowFrame");
        assert_eq!(
            windows.len(),
            1,
            "each display draws its own strip's window alone, from {scenario}: {tree:#?}"
        );
        let said = texts(&tree);
        let bar: Vec<&String> = said
            .iter()
            .filter(|text| {
                text.contains("Notifications") || text.contains("Tilo") || text.contains("Showing")
            })
            .collect();
        let bells = said
            .iter()
            .filter(|text| text.contains("Notifications"))
            .count();
        assert_eq!(
            bells,
            usize::from(whole_bar),
            "the display in use carries the whole bar, the other the compact one: {bar:?}"
        );
        assert!(
            said.iter().any(|text| text.contains("4:28 PM")),
            "every display's bar keeps the time: {bar:?}"
        );
        capture(&mut shell, name);
    }
}

#[test]
fn the_strip_menu_uses_the_bar_for_one_or_many_strips() {
    for (scenario, name) in [
        ("the dock on the left", "single-strip"),
        ("three strips of places", "strip-navigation"),
    ] {
        let mut shell = StagedWindow::staged(
            scenario,
            (1280, 800),
            tilo_ui_base::Theme::dark().with_reduce_motion(true),
        );
        let said = shell.said();
        if name == "single-strip" {
            assert!(said.iter().any(|label| label == "Strip Main"), "{said:?}");
            assert!(said.iter().any(|label| label == "Main"));
        } else {
            assert!(
                said.iter().any(|label| label == "Next strip: List"),
                "{said:?}"
            );
        }
        capture(&mut shell, name);
    }
}

/// `shell` drawn in the dark theme it was staged in and again in the light one, saved as
/// `{name}-dark.png` and `{name}-light.png` beside the build: a source tree read from a test may
/// be read-only.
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
        .relayout_themed((1280, 800), light)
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

/// The last shortcut must fit above the dock even on a short phone.
/// Drive both the shortcut row and a card through their painted positions.
#[test]
fn empty_workspace_opens_the_chosen_shortcut_without_scrolling() {
    for size in [(320, 568), (1280, 800)] {
        let mut shell = StagedWindow::staged(
            "the default shell",
            size,
            tilo_ui_base::Theme::dark().with_reduce_motion(true),
        );
        for (label, slug) in [("Catch up", "activity"), ("Tasks", "tasks")] {
            shell.called.take();
            shell.press(label);
            let calls = shell.called.calls();
            assert!(
                calls.iter().any(|(name, args)| name.ends_with("launchpad")
                    && args.iter().any(|(key, value)| key == "card"
                        && matches!(value, tilolang_runtime::Value::Text(card) if card == slug))),
                "{label} at {size:?}: {calls:?}"
            );
        }
    }
}

#[test]
fn empty_workspace_resumes_personal_work_from_the_keyboard() {
    for (size, history) in [((320, 568), "History"), ((1280, 800), "Show all")] {
        let mut shell = StagedWindow::staged(
            "returning to an empty workspace",
            size,
            tilo_ui_base::Theme::light().with_reduce_motion(true),
        );
        assert!(!shell.shows("Another member's notebook"));
        assert_eq!(shell.shows("Release planning"), size.0 == 1280);
        shell.press(history);
        assert!(shell.ran("recents"));
        let mut visited = Vec::new();
        for _ in 0..20 {
            if shell.holds_keyboard().as_deref() == Some("Q3 plan") {
                break;
            }
            visited.push(shell.holds_keyboard());
            shell.harness.key("Tab");
            shell.exchange();
        }
        assert_eq!(
            shell.holds_keyboard().as_deref(),
            Some("Q3 plan"),
            "{visited:?}"
        );
        let note = shell
            .harness
            .focused_access_node()
            .unwrap()
            .item
            .clone()
            .unwrap();
        shell.harness.key("Enter");
        shell.exchange();
        let shown = shell.instance.shown_targets();
        assert!(
            shown.iter().any(|target| target.id_string() == note),
            "Enter on {note} showed {shown:?}: {:?}",
            shell.said()
        );
    }
}
