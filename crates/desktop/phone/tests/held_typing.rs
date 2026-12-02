//! What a person types in the shell after opening an app, before the app's window has drawn,
//! reaches the app's window in the order it was typed: the phone's window hands on one queue as
//! the view it shows switches from the shell's window to the app's, so the switch strands nothing.
//!
//! An empty notebook has no field under the keyboard as Notes opens, so what a person types then
//! is typing ahead: Notes keeps it for the field the keyboard reaches next, and the title of the
//! note they open shows it, in the order it went. The test opens Notes from the shell, presses a
//! key Notes declares and types a title before its window draws, then opens a note's page and
//! reads the title.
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

    // The person opens their own workspace.
    let workspace = aim(&mut window, &own_name);
    window.tap_at(
        workspace[0] + workspace[2] / 2.0,
        workspace[1] + workspace[3] / 2.0,
    );

    // They tap Notes and type its title at once, before any frame can draw its window: the
    // window's one queue hands the letters on in the order they were typed.
    let notes = aim(&mut window, "Notes");
    let (x, y) = (notes[0] + notes[2] / 2.0, notes[1] + notes[3] / 2.0);
    window.send(&ui::synthetic_input::cursor_moved(x, y));
    window.send(&ui::synthetic_input::mouse_input(
        ui::winit::event::ElementState::Pressed,
        ui::winit::event::MouseButton::Left,
    ));
    window.send(&ui::synthetic_input::mouse_input(
        ui::winit::event::ElementState::Released,
        ui::winit::event::MouseButton::Left,
    ));
    window.type_text(TITLE);

    support::until("the letters typed as Notes opened reach its title", || {
        frames(&mut window);
        let shown = shown_text(&window);
        if shown.iter().any(|text| text == TITLE) {
            Ok(())
        } else {
            Err(format!("the window shows {shown:?}"))
        }
    });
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
    window.send(&ui::synthetic_input::cursor_moved(206.0, 500.0));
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
