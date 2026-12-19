//! A scenario fills the workspace before its window opens on it: the state the scenario writes is
//! the state the window's opening reads. An app whose window keeps its place in a panel of its
//! own (as Files keeps a window's folder and its choice) opens on the panel the scenario staged,
//! never on the empty one its opening made for itself.
//!
//! Both a window's opening and a scenario run as the person; the order is what decides whose
//! panel the window reads.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions: a failed step is the finding"
)]

mod support;

use std::path::Path;
use std::rc::Rc;

use tilolang_window::{Opening, Packages, Window};

use support::{said, settle, shows};

const APP: &str = "test.scenario_state";

/// The fixture's packages, compiled as `tilolang build` compiles them.
fn packages() -> Rc<Packages> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenario_state");
    let (built, platform) = tilolang_tilo::platform::compile(
        &dir,
        &[],
        &mut tilolang_tilo::tilolang::OsEntropy::default(),
    )
    .expect("the fixture compiles");
    Rc::new(Packages::new(
        Rc::new(built.into_iter().map(|package| package.compiled).collect()),
        platform,
    ))
}

#[test]
fn a_scenario_that_writes_the_windows_own_state_opens_the_window_on_it() {
    let packages = packages();
    let mut opening = Opening::new((1280, 800), tilo_ui_base::Theme::light());
    opening.scenario = Some("at a place");
    let mut window: Window = Window::open(APP, &packages, opening).expect("the window opens");
    settle(&mut window);
    assert!(
        shows(&window, "Place: Documents"),
        "the window stands where the scenario put it: {:?}",
        said(&window)
    );
    assert!(
        shows(&window, "Chosen: 1"),
        "the scenario's choice is the window's: {:?}",
        said(&window)
    );
    assert!(
        !shows(&window, "Place: Home"),
        "not the empty panel the window's opening made: {:?}",
        said(&window)
    );
}

#[test]
fn a_returned_display_opens_without_a_launcher_window_behind_it() {
    let packages = packages();
    let staged = || {
        let mut opening = Opening::new((1280, 800), tilo_ui_base::Theme::light());
        opening.scenario = Some("a desktop");
        opening
    };
    let mut window = Window::open(APP, &packages, staged()).expect("desktop opens");
    settle(&mut window);
    assert!(window.is_screen());
    assert_eq!(window.instance.shown_targets().len(), 1);
    assert!(shows(&window, "On the desktop"));
    assert!(!shows(&window, "Place: Home"));
    let web = tilolang_window::ProtocolWindow::open(APP, &packages, staged()).expect("web desktop");
    assert!(web.screen);
    assert_eq!(web.instance.shown_targets().len(), 1);

    let mut launcher = staged();
    launcher.root.root = Some("holder".to_owned());
    let explicit = Window::open(APP, &packages, launcher).expect("explicit window");
    assert!(!explicit.is_screen());
}
