//! What a person types in the shell after opening an app, before the app's window has drawn,
//! reaches the app's window in the order it was typed: the phone's window hands on one queue as
//! the view it shows switches from the shell's window to the app's, so the switch strands nothing.
//!
//! The person made one untitled note before restarting. They open Notes from the phone shell
//! and type while it opens. The note's title field must show the whole word in order.
//!
//! The daemon reads its places from the process's environment, so this binary is one test, as
//! `workspace_apps.rs` is.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

// The server admits the phone's records through an Automerge worker: this binary is that
// worker, as the server host's own is.
tilo_automerge_isolate::test_worker!();

#[path = "common/carried.rs"]
mod carried;
mod server;
mod support;

use std::time::Duration;

use ui::launch::LaunchArgs;
use ui::widget::Widget as _;

/// The title the person typed while Notes was on its way.
const TITLE: &str = "hello";

#[test]
fn keys_typed_after_the_shell_opens_an_app_reach_its_window_in_order() {
    let _home = support::Home::new();
    let scratch = tempfile::tempdir().unwrap();
    server::install_on_device(&server::notes_tapp(scratch.path()));
    carried::declare();

    // The phone's person and workspace, with a note in Notes' notebook.
    let mut phone =
        tilo_runtime::in_process::Device::start(&support::profile()).expect("the phone's daemon");
    phone.found().expect("the phone starts its person");
    let devices = support::until("the phone is its new person's", || {
        let devices = phone.devices().map_err(|error| format!("{error:#}"))?;
        if devices.signed_in && !devices.workspaces.is_empty() {
            Ok(devices)
        } else {
            Err(format!("{devices:?}"))
        }
    });
    let own = devices
        .own
        .clone()
        .filter(|own| !own.is_empty())
        .expect("the phone is in its own workspace");
    let own_name = devices
        .workspaces
        .iter()
        .find(|workspace| workspace.key == own)
        .map(|workspace| workspace.name.clone())
        .expect("the phone lists its own workspace by its name");
    server::notes_listed(&phone, &own);
    {
        let mut notes = server::notes_opened(&phone, &own);
        support::until("Notes shows Notes", || {
            notes.update(&(), &());
            notes
                .view()
                .and_then(tilo_app_window::AppWindow::title)
                .map(drop)
                .ok_or_else(|| "Notes is starting".to_owned())
        });
        server::press("Notes offers New note", &mut notes, "new_note");
        support::until("the note stands in Notes", || {
            notes.update(&(), &());
            server::note_in(&notes)
        });
    }
    phone.stop().expect("the phone's daemon stops");

    // Launched again, as the APK's `android_main` launches it: the device starts, and its window
    // is handed its connection to the person's workspace.
    tilo_phone::start().expect("the phone's device starts as its launch starts it");
    assert!(
        ui::launch::connection_handed(),
        "the phone's window is handed its connection to the person's workspace"
    );
    let spec = ui::mount::spec(tilo_phone::mount());
    let args = LaunchArgs::component();
    let app = spec
        .build_window(&args)
        .expect("the phone's window opens, joined to the workspace");
    // Wide enough for Notes to show its note beside the tree, where its title is drawn.
    let mut window = ui::headless::Driver::showing(app, (1000, 900));

    window.note_person_input(true);

    // The person opens their own workspace.
    let workspace = aim(&mut window, &own_name);
    window.tap_at(
        workspace[0] + workspace[2] / 2.0,
        workspace[1] + workspace[3] / 2.0,
    );

    // Hand the row press and the letters to the window in one burst. By default the driver
    // runs a frame after each event, giving Notes time to open between the press and the keys.
    launch(&mut window, TITLE);
    let note = read_title(&mut window, TITLE);
    frames(&mut window);
    assert_eq!(read_title(&mut window, TITLE), note);
    // The person chooses a different editor. A fresh launch must not force focus back.
    type_in_tag_field(&mut window);
    assert_eq!(read_title(&mut window, TITLE), note);

    back(&mut window);
    launch(&mut window, "z");
    assert_eq!(read_title(&mut window, TITLE), note);
    let title = named_rect(&window, "Title").unwrap();
    window.click_at(title[0] + title[2] / 2.0, title[1] + title[3] / 2.0);
    window.key("End");
    window.type_text("!");
    assert_eq!(read_title(&mut window, "hello!"), note);
    // Create a second note, then select it. Check both record identities after reopening.
    let new = named_rect(&window, "New note").expect("Notes offers New note");
    window.click_at(new[0] + new[2] / 2.0, new[1] + new[3] / 2.0);
    let other = aim(&mut window, "Untitled");
    window.click_at(other[0] + other[2] / 2.0, other[1] + other[3] / 2.0);
    let second = read_title(&mut window, "");
    assert_ne!(second, note);
    let title = named_rect(&window, "Title").unwrap();
    window.click_at(title[0] + title[2] / 2.0, title[1] + title[3] / 2.0);
    window.type_text("é");
    assert_eq!(read_title(&mut window, "é"), second);
    back(&mut window);
    launch(&mut window, "");
    let first = aim(&mut window, "hello!");
    window.click_at(first[0] + first[2] / 2.0, first[1] + first[3] / 2.0);
    assert_eq!(read_title(&mut window, "hello!"), note);
    let other = aim(&mut window, "é");
    window.click_at(other[0] + other[2] / 2.0, other[1] + other[3] / 2.0);
    assert_eq!(read_title(&mut window, "é"), second);
}

fn type_in_tag_field(window: &mut ui::headless::Driver) {
    let tag = window
        .inspection()
        .root
        .nodes()
        .into_iter()
        .find(|node| {
            node.semantics.as_ref().is_some_and(|field| {
                field.name.as_deref() == Some("New tag") && field.role == ui::a11y::Role::TextInput
            })
        })
        .expect("the tag input")
        .rect;
    window.click_at(tag[0] + tag[2] / 2.0, tag[1] + tag[3] / 2.0);
    window.type_text("blue");
    frames(window);
    assert!(window.inspection().root.nodes().into_iter().any(|node| {
        node.semantics.as_ref().is_some_and(|field| {
            field.name.as_deref() == Some("New tag") && field.value.as_deref() == Some("blue")
        })
    }));
}

fn back(window: &mut ui::headless::Driver) {
    frames(window);
    assert!(window.nav_gesture(ui::gesture::NavDirection::Back));
    frames(window);
    assert!(
        named_rect(window, "Title").is_none(),
        "Back should leave Notes: {:?}",
        shown_text(window)
    );
}

fn launch(window: &mut ui::headless::Driver, text: &str) {
    let notes = aim(window, "Notes");
    window.set_coalesce_input_frames(true);
    window.click_at(notes[0] + notes[2] / 2.0, notes[1] + notes[3] / 2.0);
    window.type_text(text);
    window.set_coalesce_input_frames(false);
}

fn read_title(window: &mut ui::headless::Driver, expected: &str) -> String {
    support::until("the selected Notes title is visible", || {
        frames(window);
        let inspection = window.inspection();
        inspection
            .root
            .nodes()
            .into_iter()
            .find_map(|node| {
                let [x, y, w, h] = node.rect;
                let field = node.semantics.as_ref()?;
                let target = field.action_target.as_deref()?;
                (w > 0.0
                    && h > 0.0
                    && x < 1000.0
                    && y < 900.0
                    && x + w > 0.0
                    && y + h > 0.0
                    && field.role == ui::a11y::Role::TextInput
                    && target.starts_with("dpj7scfe:tl:so.tilo.notes:")
                    && field.value.as_deref() == Some(expected))
                .then(|| target.to_owned())
            })
            .ok_or_else(|| format!("expected {expected:?}, saw {:?}", shown_text(window)))
    })
}

/// Run a few of the window's frames, as a window's loop would.
fn frames(window: &mut ui::headless::Driver) {
    for _ in 0..4 {
        let _ = window.poll_frame();
        window.relayout();
    }
}

/// Run the window's frames until it shows the row a person reads as `name` in view, scrolling
/// the list to it, and say where it stands.
fn aim(window: &mut ui::headless::Driver, name: &str) -> [f64; 4] {
    // The pointer rests over the list: a wheel is read where the pointer stands.
    window.hover_at(206.0, 500.0);
    scroll_to(window, name);
    // What a person taps is the row where it stands once the list stops.
    let mut last = None;
    support::until(&format!("the row {name} stands still in view"), || {
        frames(window);
        std::thread::sleep(Duration::from_millis(5));
        let now = named_rect(window, name).filter(in_view);
        if let Some(row) = now
            && now.zip(last).is_some_and(|(now, last)| near(now, last))
        {
            return Ok(row);
        }
        last = now;
        Err("the row is still moving".to_owned())
    })
}

/// Wheel the window's list until the row a person reads as `name` stands in view. A wheel moves
/// the list a line at a time and leaves it still, so the row stays where the person then taps it.
fn scroll_to(window: &mut ui::headless::Driver, name: &str) {
    support::until(&format!("the window shows {name} in view"), || {
        frames(window);
        std::thread::sleep(Duration::from_millis(5));
        match named_rect(window, name) {
            Some(rect) if in_view(&rect) => Ok(()),
            Some(rect) if rect[1] + rect[3] / 2.0 < 80.0 => {
                // The row went over the top: the wheel back brings it down.
                window.scroll(0.0, 3.0);
                Err("the row is over the top".to_owned())
            }
            _ => {
                // The row stands further down: the wheel down brings it up.
                window.scroll(0.0, -3.0);
                Err("the row stands below the window".to_owned())
            }
        }
    });
}

/// Whether two laid-out rectangles are the same place, up to a fraction of a pixel.
fn near(one: [f64; 4], other: [f64; 4]) -> bool {
    one.iter()
        .zip(other.iter())
        .all(|(one, other)| (one - other).abs() < 0.5)
}

/// Whether `rect` stands in the window a person sees, under the bar and over the foot.
fn in_view(rect: &[f64; 4]) -> bool {
    let y = rect[1] + rect[3] / 2.0;
    (80.0..860.0).contains(&y)
}

/// Where the window shows the control or text a person reads as `name`, as `[x, y, width,
/// height]`.
fn named_rect(window: &ui::headless::Driver, name: &str) -> Option<[f64; 4]> {
    window
        .inspection()
        .root
        .nodes()
        .into_iter()
        .find(|node| {
            node.rect[2] > 0.0
                && node.rect[3] > 0.0
                && node
                    .semantics
                    .as_ref()
                    .is_some_and(|semantics| semantics.name.as_deref() == Some(name))
        })
        .map(|node| node.rect)
}

/// Everything the window says, from its accessibility tree: what a person reads.
fn shown_text(window: &ui::headless::Driver) -> Vec<String> {
    let shown = window.inspection();
    let mut out = Vec::new();
    for node in shown.root.nodes() {
        if let Some(semantics) = node.semantics.as_ref() {
            collect_text(semantics, &mut out);
        }
    }
    out
}

fn collect_text(node: &ui::a11y::AccessNode, out: &mut Vec<String>) {
    for text in [
        node.name.as_deref(),
        node.value.as_deref(),
        node.description.as_deref(),
        node.title.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        out.push(text.to_owned());
    }
    for child in &node.children {
        collect_text(child, out);
    }
}
