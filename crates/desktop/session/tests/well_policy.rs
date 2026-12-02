//! A tilolang shell's frames put a well where a place's window goes (shell.md §8): a window maps
//! into the desktop's tab model, taking the tab id as its well's key, and stands exactly at the
//! well's rectangle. A well that moves without changing size (a canvas pan) moves its window in
//! the same frame, and with nothing changing no view runs and no client is configured.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    reason = "test fixtures: a failed step is the assertion"
)]

use tilo_compositor::policy::{LayoutPoint, LayoutRect};
use tilo_compositor::{WindowInfo, WindowPolicy as _};

use tilo_app::map::Map;
use tilo_app::map::PinPlace;
use tilo_session::platform::surfaces::{WellPolicy, desktop};
use tilo_ui_base::widget::Element;
use ui::headless::Driver;
use ui::widget::Column;
use ui::{widget::Wells, widget::WindowWell, widget::window_well};

/// The desktop a shell's windows are placed on: a window of 640×480 across a 1280×800 output.
const VIEWPORT: (u32, u32) = (640, 480);

/// A logical length as the policy rounds it onto the desktop.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a well's logical pixels, far inside i32"
)]
fn round(value: f64) -> i32 {
    value.round() as i32
}

fn output() -> Vec<LayoutRect> {
    vec![LayoutRect::new((0, 0).into(), (1280, 800).into())]
}

fn window(id: u64, app: &str) -> WindowInfo {
    WindowInfo {
        id,
        app_id: Some(app.into()),
        title: Some(app.into()),
        ..WindowInfo::default()
    }
}

/// A frame as the shell's views build it, laid out with its wells reporting into `wells` — the
/// handle the policy placing its windows shares — for as long as it stands.
struct Frame {
    /// Laid out, and kept alive: the wells hold while it does.
    #[expect(dead_code, reason = "kept only so the frame stays laid out")]
    harness: Driver,
    _wells: window_well::Installed,
}

impl Frame {
    /// The frame the shell draws: a fixed bar of `bar` logical pixels, then the well for `place`
    /// filling the rest of the window.
    fn new(wells: Wells, bar: f32, place: &str, viewport: (u32, u32)) -> Self {
        let frame: Element = Box::new(
            Column::new()
                .with_no_padding()
                .push(Box::new(tilo_ui_base::widget::Spacer::fixed(bar)))
                .push(Box::new(WindowWell::new(place))),
        );
        let mut harness = Driver::new(ui::State::new(), frame, viewport);
        let installed = window_well::install(wells);
        harness.relayout();
        Self {
            harness,
            _wells: installed,
        }
    }
}

/// The window of an app as the session maps it, and the key its well takes: its tab.
fn mapped(policy: &mut WellPolicy, id: u64, app: &str) -> (WindowInfo, String) {
    let window = window(id, app);
    let _ = policy.initial_size(&window, &output());
    let key = policy
        .well_key(id)
        .expect("the desktop gave the window its tab");
    (window, key)
}

#[test]
fn a_window_opens_at_exactly_its_wells_rectangle() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let outputs = output();
    let (window, key) = mapped(&mut policy, 41, "org.example.App");
    // The shell lays a frame out: its bar of 48 logical pixels over the well of that place.
    let wells = policy.wells();
    let _frame = Frame::new(wells.clone(), 48.0, &key, VIEWPORT);
    let well = wells
        .well(&key)
        .unwrap_or_else(|| panic!("the well of place {key} is on screen"));
    assert!(
        well.y0 >= 48.0 && well.y1 > well.y0 && well.width() > 0.0,
        "the well stands under the frame's bar and takes the room left it: {well:?}"
    );
    // The policy gives the window the desktop's tab, and places it exactly there.
    let size = policy
        .initial_size(&window, &outputs)
        .expect("the well's size");
    assert_eq!(
        size,
        (round(well.width()), round(well.height())),
        "the window opens at its well's size"
    );
    let at = policy.place(&window, size, &outputs);
    assert_eq!(
        at,
        LayoutPoint::from((round(well.x0), round(well.y0))),
        "and stands at its well's corner"
    );
    // Laid out again with the well where it is, the client is not configured.
    let arranged = policy
        .arrange(
            &[(window.clone(), LayoutRect::new(at, size.into()))],
            &outputs,
        )
        .expect("a placement");
    assert_eq!(arranged.len(), 1);
    let (same, _rest) = arranged.split_first().expect("the window is arranged");
    assert_eq!(same.location, at);
    assert!(
        same.size.is_none(),
        "a well that did not change size leaves the client alone"
    );
}

#[test]
fn a_well_that_moves_moves_its_window_in_the_same_frame_without_running_the_view() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let outputs = output();
    let (window, key) = mapped(&mut policy, 42, "org.example.App");
    // A canvas: the place's well at a point on a pannable surface.
    let wells = policy.wells();
    let canvas: Element = Box::new(Map::new().pin(
        "pin",
        PinPlace {
            x: 100.0,
            y: 100.0,
            width: 400.0,
            height: None,
            band: 0.0,
            hug: false,
            grows: false,
        },
        Box::new(WindowWell::new(key.clone())),
    ));
    let mut harness = Driver::new(ui::State::new(), canvas, VIEWPORT);
    let _installed = window_well::install(wells.clone());
    harness.relayout();
    let before = wells.well(&key).expect("the well is on screen");
    let size = policy.initial_size(&window, &outputs).expect("a size");
    let at = policy.place(&window, size, &outputs);
    assert_eq!(
        at,
        LayoutPoint::from((round(before.x0), round(before.y0))),
        "the window at the pin"
    );
    // The canvas pans: the frame a pan runs moves the well, and the policy places the window
    // where the well stands now — the same frame, with no view run.
    let map = harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<Map>())
        .expect("the canvas is the root");
    let mut camera = map.camera();
    camera.pan_by(ui::kurbo::Vec2::new(60.0, 40.0));
    map.set_camera(camera);
    // The canvas lays its pins out again from the camera it now holds: a layout pass, not a
    // view run.
    harness.recompose().expect("the canvas lays out");
    let after = wells.well(&key).expect("the well is still on screen");
    assert_ne!(after, before, "the pan moved the well");
    let moved = policy.place(&window, size, &outputs);
    assert_eq!(
        moved,
        LayoutPoint::from((round(after.x0), round(after.y0))),
        "the window moved with its well in the same frame"
    );
    assert!(
        policy
            .arrange(&[(window, LayoutRect::new(at, size.into()))], &outputs)
            .expect("a placement")
            .first()
            .expect("the window is arranged")
            .size
            .is_none(),
        "a well that only moved leaves the client's size alone"
    );
}

#[test]
fn a_place_with_no_well_on_screen_waits_off_the_output() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let outputs = output();
    let (window, key) = mapped(&mut policy, 43, "org.example.App");
    // The shell lays out a frame for another place: this one's well is not on screen.
    let wells = policy.wells();
    let _frame = Frame::new(wells.clone(), 48.0, "another place", VIEWPORT);
    assert!(wells.well(&key).is_none(), "no well on screen");
    let at = policy.place(&window, (100, 100), &outputs);
    assert!(at.x < 0, "the window waits off the output, at {at:?}");
    let arranged = policy
        .arrange(
            &[(window, LayoutRect::new(at, (100, 100).into()))],
            &outputs,
        )
        .expect("a placement");
    let (off, _rest) = arranged.split_first().expect("the window is arranged");
    assert!(off.location.x < 0, "still off the output");
}

#[test]
fn a_well_that_leaves_the_screen_leaves_its_window_off_the_output() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let outputs = output();
    let (window, key) = mapped(&mut policy, 44, "org.example.App");
    let wells = policy.wells();
    let frame = Frame::new(wells.clone(), 48.0, &key, VIEWPORT);
    assert!(wells.well(&key).is_some());
    drop(frame);
    assert!(
        wells.well(&key).is_none(),
        "the frame is gone: its well leaves the screen and its window waits off the output"
    );
    let at = policy.place(&window, (100, 100), &outputs);
    assert!(at.x < 0);
}

#[test]
fn with_nothing_changing_no_client_is_configured_and_no_well_reported_twice() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let outputs = output();
    let (window, key) = mapped(&mut policy, 45, "org.example.App");
    let wells = policy.wells();
    let frame = Frame::new(wells.clone(), 48.0, &key, VIEWPORT);
    let well = wells.well(&key).expect("the well is on screen");
    let at = LayoutPoint::from((round(well.x0), round(well.y0)));
    let size = (round(well.width()), round(well.height()));
    let windows = [(window, LayoutRect::new(at, size.into()))];
    // The generation moves only when a well reports something new.
    let generation = wells.generation();
    for _ in 0..200 {
        let arranged = policy.arrange(&windows, &outputs).expect("a placement");
        assert_eq!(arranged.len(), 1);
        let (laid, _rest) = arranged.split_first().expect("the window is arranged");
        assert_eq!(laid.location, at);
        assert!(
            laid.size.is_none(),
            "a well that did not change size leaves its window's client alone"
        );
    }
    assert_eq!(
        wells.generation(),
        generation,
        "nothing moved, so nothing was reported"
    );
    drop(frame);
}

/// A window whose client rounds what it commits to a grid of cells, as a terminal does: told a
/// size, it draws the largest whole number of cells that fits and commits that. It is the
/// client `well_policy` places, and the size it last committed is what the compositor lists
/// it at.
struct Cells {
    /// The width and height of one cell, in logical pixels.
    cell: (i32, i32),
    /// What it last committed.
    committed: (i32, i32),
}

impl Cells {
    /// A client of `cell` pixels that opens at `asked`.
    fn new(cell: (i32, i32), asked: (i32, i32)) -> Self {
        Self {
            cell,
            committed: (asked.0 / cell.0 * cell.0, asked.1 / cell.1 * cell.1),
        }
    }

    /// The size this client commits when it is told `asked`.
    fn rounded(&self, asked: (i32, i32)) -> (i32, i32) {
        (
            (asked.0 / self.cell.0 * self.cell.0).max(self.cell.0),
            (asked.1 / self.cell.1 * self.cell.1).max(self.cell.1),
        )
    }
}

/// A policy that hands its windows wherever the desktop's own towers stand, and records every
/// size it configured a client to: what a click on a window must never add to.
#[test]
fn a_client_that_rounds_its_commit_to_a_cell_grid_is_never_configured_again_by_a_click() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let outputs = output();
    let (window, key) = mapped(&mut policy, 46, "org.example.Terminal");
    let wells = policy.wells();
    let _frame = Frame::new(wells.clone(), 48.0, &key, VIEWPORT);
    let well = wells.well(&key).expect("the well is on screen");
    let at = LayoutPoint::from((round(well.x0), round(well.y0)));
    let asked = (round(well.width()), round(well.height()));
    // The client rounds the well's size to its own cells, as a terminal does.
    let mut client = Cells::new((17, 29), asked);
    assert_ne!(
        client.committed, asked,
        "precondition: the client's cells do not divide the well exactly"
    );
    // The window opens: the policy lays it out once, and the client commits its cells.
    let arranged = policy
        .arrange(
            &[(window.clone(), LayoutRect::new(at, client.committed.into()))],
            &outputs,
        )
        .expect("a placement");
    if let Some(size) = arranged.first().and_then(|laid| laid.size) {
        client.committed = client.rounded(size);
    }
    // Ten clicks on the window: each one a press and a release, each asking the policy to lay
    // the windows out again (what the compositor does after every frame's input). None of them
    // may configure it: the client committed a size within the room its well gives it, and a
    // click changes no room.
    let mut configured: Vec<(i32, i32)> = Vec::new();
    for _ in 0..10 {
        let current = LayoutRect::new(at, client.committed.into());
        let arranged = policy.arrange(&[(window.clone(), current)], &outputs);
        let arranged = arranged.expect("a placement");
        let (laid, _rest) = arranged.split_first().expect("the window is arranged");
        if let Some(size) = laid.size
            && size != client.committed
        {
            configured.push(size);
            client.committed = client.rounded(size);
        }
        assert_eq!(laid.location, at, "the window stays where its well is");
    }
    assert_eq!(
        configured,
        Vec::<(i32, i32)>::new(),
        "a click never configures a client that committed a size within its constraint"
    );
}

#[test]
fn a_windows_content_is_found_where_its_well_stands_not_where_the_desktop_reckons() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let shell = desktop(tilo_desktop_model::WorkspaceId::new(), 7);
    let mut policy = shell.well_policy();
    let outputs = output();
    let (window, key) = mapped(&mut policy, 43, "org.example.App");
    // The shell's frame: a bar of 88 logical pixels over the well, which the desktop's own layout
    // of strips and gutters knows nothing of.
    let wells = policy.wells();
    let _frame = Frame::new(wells.clone(), 88.0, &key, VIEWPORT);
    let well = wells.well(&key).expect("the well is on screen");
    let size = policy.initial_size(&window, &outputs).expect("a size");
    let at = policy.place(&window, size, &outputs);
    policy
        .arrange(&[(window, LayoutRect::new(at, size.into()))], &outputs)
        .expect("a placement");
    // Where the desktop says the window's content stands is where a control the window describes
    // is offered, and where a point aimed at it lands: the well's, where the window is.
    let tab = shell.tab_of(43).expect("the window has its tab");
    let content = shell
        .with_policy(|policy| policy.handle().shown_tabs())
        .into_iter()
        .find_map(|(shown, rect)| (shown == tab).then_some(rect))
        .expect("the window is shown");
    assert_eq!(
        (content.x0, content.y0, content.width(), content.height()),
        (
            f64::from(round(well.x0)),
            f64::from(round(well.y0)),
            well.width(),
            well.height()
        ),
        "the window's content stands in its well"
    );
}

/// Every pass that lays the shell out reports its wells: a theme switch, input and a move each
/// run one, and a window whose well went unreported would wait off screen until the next
/// layout, showing the shell's background where the window stood.
#[test]
fn a_window_stays_in_its_well_through_a_theme_switch_input_and_a_move() {
    use tilo_session::platform::surfaces::WidgetSurface;
    use tilo_session_core::surface::Placement;

    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let outputs = output();
    let (window, key) = mapped(&mut policy, 43, "org.example.App");
    let frame: Element = Box::new(
        Column::new()
            .with_no_padding()
            .push(Box::new(tilo_ui_base::widget::Spacer::fixed(48.0)))
            .push(Box::new(WindowWell::new(key.clone()))),
    );
    let placement = Placement {
        origin: (0, 0),
        size: VIEWPORT,
        scale: 1.0,
    };
    let mut surface = WidgetSurface::new(frame, placement, true);
    let wells = policy.wells();
    surface.install_wells(Some(wells.clone()));
    surface.relayout();
    let size = policy.initial_size(&window, &outputs).expect("a size");
    let at = policy.place(&window, size, &outputs);
    let stands = |policy: &mut WellPolicy, why: &str| {
        let well = wells
            .well(&key)
            .unwrap_or_else(|| panic!("{why}: the well of place {key} is reported"));
        let placed = policy
            .arrange(
                &[(window.clone(), LayoutRect::new(at, size.into()))],
                &outputs,
            )
            .expect("a placement");
        let placed = placed.first().expect("the window is arranged");
        assert_eq!(
            placed.location,
            LayoutPoint::from((round(well.x0), round(well.y0))),
            "{why}: the window stands in its well"
        );
    };
    stands(&mut policy, "laid out");
    surface.set_theme(tilo_ui_base::Theme::dark());
    stands(&mut policy, "after the switch to dark");
    surface.set_theme(tilo_ui_base::Theme::light());
    stands(&mut policy, "after the switch back to light");
    let _ = surface.key_input(&tilo_session_core::surface::SurfaceKey {
        keycode: 30,
        at: std::time::Instant::now(),
        pressed: true,
        repeat: false,
        keysym: 0x61,
        unmodified_keysym: 0x61,
        latin_keysym: 0x61,
        text: Some("a".into()),
        modifiers: tilo_session_core::surface::KeyModifiers::default(),
    });
    stands(&mut policy, "after a key");
    surface.set_placement(Placement {
        origin: (40, 30),
        size: (VIEWPORT.0 + 100, VIEWPORT.1),
        scale: 1.0,
    });
    let moved = wells
        .well(&key)
        .expect("the well is reported after the move");
    assert!(
        moved.x0 >= 40.0 && moved.y0 >= 30.0 + 48.0,
        "the well reports where the moved surface stands: {moved:?}"
    );
    stands(&mut policy, "after the move");
}

/// A card an app draws floats over the windows where the layer puts it: the compositor stands it
/// above them, and it takes no focus as it shows, so the person's keys stay in the window they work
/// in. A window of the shell's own takes its tab, and the focus, as before.
#[test]
fn a_card_stands_over_the_windows_and_leaves_the_focus_where_it_is() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let shell = desktop(tilo_desktop_model::WorkspaceId::new(), 7);
    let mut policy = shell.well_policy();
    let outputs = output();
    let (window, _key) = mapped(&mut policy, 44, "org.example.App");
    assert!(
        !policy.overlay(&window) && policy.focus_on_map(&window),
        "an app's own window is no card: it stands among the windows and takes the focus"
    );
    // The app's route asks to float: the session grants its card and the layer places it.
    let at = ui::kurbo::Rect::new(900.0, 40.0, 1200.0, 200.0);
    shell.with_policy(|policy| policy.cards().place("r0ute", (300, 160), Some(at)));
    let card = window_of(45, "so.tilo.shell-float.r0ute");
    assert_eq!(
        policy.initial_size(&card, &outputs),
        Some((300, 160)),
        "the card opens at the size its app asked for"
    );
    assert!(
        policy.well_key(45).is_none(),
        "the card takes no tab of the shell's"
    );
    assert!(
        policy.overlay(&card),
        "the card stands over the windows, not among them"
    );
    assert!(
        !policy.focus_on_map(&card),
        "the card takes no focus as it shows"
    );
    assert_eq!(
        policy.place(&card, (300, 160), &outputs),
        LayoutPoint::from((900, 40)),
        "it stands where the layer put it"
    );
    assert_eq!(
        policy.focused(),
        Some(44),
        "the window the person works in keeps the focus"
    );
}

/// The keys a person types at a window on its way to them wait for it: a window the shell placed
/// takes the focus but has drawn nothing, so a key sent now would reach no one. Once it shows a
/// buffer (the compositor lists it) the keys flow again, and a window gone before it showed holds
/// nothing either.
#[test]
fn keys_wait_for_the_window_in_front_until_it_shows() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let outputs = output();
    assert!(
        policy.keyboard_awaits_window().is_none(),
        "with no window coming, no key waits"
    );
    let (window, _key) = mapped(&mut policy, 46, "org.example.App");
    assert_eq!(policy.focused(), Some(46), "the new window is in front");
    assert!(
        policy.keyboard_awaits_window().is_some(),
        "the keys wait for the window in front, which has not shown yet"
    );
    let size = policy.initial_size(&window, &outputs).expect("a size");
    let at = policy.place(&window, size, &outputs);
    policy
        .arrange(&[(window, LayoutRect::new(at, size.into()))], &outputs)
        .expect("a placement");
    assert!(
        policy.keyboard_awaits_window().is_none(),
        "a window that has shown takes the keys at once"
    );
    // A second window opens, and goes before it shows: nothing is left to wait for.
    let (second, _key) = mapped(&mut policy, 47, "org.example.Other");
    assert!(policy.keyboard_awaits_window().is_some());
    policy.withdrawn(&second);
    assert!(
        policy.keyboard_awaits_window().is_none(),
        "a window gone before it showed holds no key"
    );
}

/// A window of `app_id` as a client names itself, made by no app the session started.
fn window_of(id: u64, app_id: &str) -> WindowInfo {
    WindowInfo {
        id,
        app_id: Some(app_id.into()),
        ..WindowInfo::default()
    }
}

/// A dialog stands centred over its window in the same pass its window's well moves: a canvas pan
/// carries the dialog with the window, never leaving it a frame behind.
#[test]
fn a_dialog_moves_with_its_windows_well_in_the_same_pass() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let outputs = output();
    let (window, key) = mapped(&mut policy, 48, "org.example.Editor");
    let wells = policy.wells();
    let canvas: Element = Box::new(Map::new().pin(
        "pin",
        PinPlace {
            x: 100.0,
            y: 100.0,
            width: 400.0,
            height: None,
            band: 0.0,
            hug: false,
            grows: false,
        },
        Box::new(WindowWell::new(key.clone())),
    ));
    let mut harness = Driver::new(ui::State::new(), canvas, VIEWPORT);
    let _installed = window_well::install(wells.clone());
    harness.relayout();
    let size = policy.initial_size(&window, &outputs).expect("a size");
    let at = policy.place(&window, size, &outputs);
    let shown = LayoutRect::new(at, size.into());
    let dialog = WindowInfo {
        parent: Some(48),
        ..window_of(49, "org.example.Editor")
    };
    assert_eq!(
        policy.initial_size(&dialog, &outputs),
        None,
        "a dialog picks its own size"
    );
    let asked = (120, 80);
    let dialog_at = policy.place(&dialog, asked, &outputs);
    let drawn = LayoutRect::new(dialog_at, asked.into());
    // The window stands at its well's whole-pixel corner, at the well's size.
    let centred = |well: ui::kurbo::Rect| {
        LayoutPoint::from((
            round(f64::from(round(well.x0)) + (well.width() - f64::from(asked.0)) / 2.0),
            round(f64::from(round(well.y0)) + (well.height() - f64::from(asked.1)) / 2.0),
        ))
    };
    let arranged = |policy: &mut WellPolicy| {
        policy
            .arrange(
                &[(window.clone(), shown), (dialog.clone(), drawn)],
                &outputs,
            )
            .expect("a placement")
            .into_iter()
            .find(|placed| placed.id == 49)
            .expect("the dialog is placed")
    };
    let before = wells.well(&key).expect("the well is on screen");
    let placed = arranged(&mut policy);
    assert_eq!(placed.location, centred(before), "centred over its window");
    assert!(placed.size.is_none(), "it keeps the size it chose");
    // The canvas pans: the window's well moves, and the dialog with it in this pass.
    let map = harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<Map>())
        .expect("the canvas is the root");
    let mut camera = map.camera();
    camera.pan_by(ui::kurbo::Vec2::new(60.0, 40.0));
    map.set_camera(camera);
    harness.recompose().expect("the canvas lays out");
    let after = wells.well(&key).expect("the well is still on screen");
    assert_ne!(after, before, "the pan moved the well");
    assert_eq!(
        arranged(&mut policy).location,
        centred(after),
        "the dialog moved with its window in the same pass"
    );
}

/// A window asking to be moved or resized by the pointer is refused: the shell lays its windows
/// out, so a grab would be undone a frame later. Covering the display stays the compositor's.
#[test]
fn a_window_asking_to_move_or_resize_itself_is_refused() {
    use tilo_compositor::WindowRequest;
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let (window, _key) = mapped(&mut policy, 50, "org.example.App");
    for refused in [
        WindowRequest::Move,
        WindowRequest::Resize(tilo_compositor::ResizeEdges::default()),
        WindowRequest::Minimize,
    ] {
        assert!(
            !policy.request(&window, &refused),
            "{refused:?} asks for nothing"
        );
    }
    assert!(policy.request(
        &window,
        &WindowRequest::Fullscreen {
            on: true,
            output: None
        }
    ));
}

/// A dialog of a window in a strip other than the one in front stands over its window: the shell
/// draws every strip of the workspace, so a window whose strip is not in front is still on screen,
/// in its well, and its dialog with it.
#[test]
fn a_dialog_of_a_window_in_another_strip_stands_over_it() {
    use tilo_session_core::desktop::navigation::ChromeEffect;
    let _settled = tilo_ui_base::motion::testing::settled();
    let shell = desktop(tilo_desktop_model::WorkspaceId::new(), 7);
    let mut policy = shell.well_policy();
    let outputs = output();
    let (editor, editor_key) = mapped(&mut policy, 52, "org.example.Editor");
    let (other, other_key) = mapped(&mut policy, 53, "org.example.Other");
    // The shell draws both windows, one under the other, as it draws each strip as a row.
    let wells = policy.wells();
    let frame: Element = Box::new(
        Column::new()
            .with_no_padding()
            .push(Box::new(WindowWell::new(editor_key.clone())))
            .push(Box::new(WindowWell::new(other_key))),
    );
    let mut harness = Driver::new(ui::State::new(), frame, VIEWPORT);
    let _installed = window_well::install(wells.clone());
    harness.relayout();
    let editor_well = wells
        .well(&editor_key)
        .expect("the editor's well is on screen");
    // The other window goes to a strip of its own, and that strip comes in front: the editor's
    // strip is not the one in front any more.
    let other_tab = shell.tab_of(53).expect("its tab");
    shell
        .with_policy(|policy| {
            policy.handle().perform_verb(&ChromeEffect::MoveToNewStrip {
                tab: other_tab.to_string(),
            })
        })
        .expect("the window moves to a strip of its own");
    shell.pass();
    let placed = |policy: &mut WellPolicy, window: &WindowInfo| {
        let size = policy.initial_size(window, &outputs).expect("a size");
        LayoutRect::new(policy.place(window, size, &outputs), size.into())
    };
    let (editor_at, other_at) = (placed(&mut policy, &editor), placed(&mut policy, &other));
    assert_eq!(
        shell.with_policy(|policy| policy.focused()),
        Some(53),
        "the other window's strip is in front"
    );
    let dialog = WindowInfo {
        parent: Some(52),
        ..window_of(54, "org.example.Editor")
    };
    assert_eq!(policy.initial_size(&dialog, &outputs), None);
    let asked = (120, 80);
    let drawn = LayoutRect::new(policy.place(&dialog, asked, &outputs), asked.into());
    let placed = policy
        .arrange(
            &[
                (editor, editor_at),
                (other, other_at),
                (dialog.clone(), drawn),
            ],
            &outputs,
        )
        .expect("a placement")
        .into_iter()
        .find(|placed| placed.id == 54)
        .expect("the dialog is placed");
    assert_eq!(
        placed.location,
        LayoutPoint::from((
            round(f64::from(round(editor_well.x0)) + (editor_well.width() - 120.0) / 2.0),
            round(f64::from(round(editor_well.y0)) + (editor_well.height() - 80.0) / 2.0),
        )),
        "the dialog stands centred over its window, whose strip is not in front"
    );
}

/// A presentation's audience window is the compositor's to place on the audience's display: the
/// shell never places it, so the keys never wait for it, even while it is the window in front.
#[test]
fn keys_never_wait_for_an_audience_window() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut policy = desktop(tilo_desktop_model::WorkspaceId::new(), 7).well_policy();
    let (_audience, _key) = mapped(&mut policy, 55, "org.example.Slides.audience");
    assert_eq!(
        policy.focused(),
        Some(55),
        "the audience window is in front"
    );
    assert!(
        policy.keyboard_awaits_window().is_none(),
        "no key waits for a window the shell never places"
    );
}
