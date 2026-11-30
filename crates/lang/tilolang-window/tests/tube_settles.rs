//! Tube's window with sample data settles: the scenario's channel opens as a page over the feed,
//! and the window's shell and the tree the app sends stand still from one frame to the next. A
//! window whose scroll bars changed its width as they came and went reflowed the feed's cards on
//! every pass and never came to rest.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

mod support;

use tilolang_window::{Opening, Window};

/// The app's own name, as its package declares it.
const APP: &str = "so.tilo.tube";

/// A window wide enough for the feed's sidebar to stand beside what it shows.
const WINDOW: (u32, u32) = (1280, 800);

/// Tube staged as its scenario `scenario`, laid out once.
fn open(scenario: &str) -> Window {
    tilo_app_window::i18n::ensure();
    let packages = support::packages_of("tube");
    let mut opening = Opening::new(WINDOW, tilo_ui_base::Theme::light());
    opening.scenario = Some(scenario);
    Window::open(APP, &packages, opening).expect("the window opens")
}

/// What the window refused of its app, if it refused anything.
fn refused(window: &Window) -> Option<String> {
    window
        .app_window_ref()
        .and_then(tilo_app_window::AppWindow::failed)
        .map(str::to_owned)
}

/// What the window composed of its app's views, as one tree.
fn composed(window: &Window) -> String {
    format!(
        "{:?}",
        window
            .app_window_ref()
            .and_then(tilo_app_window::AppWindow::composed)
            .expect("the window composed its views")
    )
}

/// The root tree the app sent, as the window holds it.
fn delivered(window: &Window) -> String {
    format!(
        "{:?}",
        window
            .app_window_ref()
            .and_then(tilo_app_window::AppWindow::root_tree)
            .expect("the app sent its root")
    )
}

/// A channel's page opens over the feed and the window comes to rest, composing the same shell
/// on every frame after it. The page moved the window where it stands, so the root the app sends
/// is the feed on every frame, never the page in turn: a window that took first one then the
/// other rebuilt its pane without end.
#[test]
fn a_channel_page_settles_and_keeps_its_root() {
    let mut window = open("a channel");
    support::settle(&mut window);
    assert_eq!(
        refused(&window),
        None,
        "the window settled on the channel's page"
    );

    let root = delivered(&window);
    let shell = composed(&window);
    for frame in 0..3 {
        support::settle(&mut window);
        assert_eq!(
            refused(&window),
            None,
            "the window stayed at rest on frame {frame}"
        );
        assert_eq!(
            delivered(&window),
            root,
            "the app sent the same root on frame {frame}"
        );
        assert_eq!(
            composed(&window),
            shell,
            "the window composed the same shell on frame {frame}"
        );
    }
}
