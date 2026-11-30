//! What the shell draws from the readings it has stands still: the same readings, drawn again,
//! give the same tree, so a window that shows it has nothing to rebuild and the patches it is
//! sent name the nodes it holds. The window takes every batch of it too, and the same readings
//! compose the same window: a desktop page's shell was reported never to settle, and a view
//! that drew one tree and then another would be how.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use tilolang_runtime::Value;

use crate::shell_staged::{SHELL, StagedWindow, ada};

/// The bar a new shell starts with, as a staged host makes the shell's document without running
/// its initial action: the test runs the app's own.
fn seed_bar(shell: &mut StagedWindow) {
    {
        let host = shell.instance.host().expect("the window runs a host");
        let meta = &host.package(SHELL).expect("the shell's package").meta;
        let document = meta
            .types
            .iter()
            .find(|ty| ty.name == "Shell")
            .expect("the shell's document type")
            .id
            .clone();
        let root = host
            .root_resource(SHELL, &document)
            .expect("the shell's document");
        let seed = meta
            .initial_of(&document)
            .expect("the shell's initial action")
            .id
            .clone();
        host.runtime()
            .invoke_action(&ada(), (seed.as_str(), vec![Value::resource(&root)]))
            .expect("the bar a new shell starts with");
    }
    shell.exchange();
}

/// The desktop, drawn twice from the readings it has, is one tree: a window shows it once and
/// rebuilds nothing of it while nothing about it changed.
#[test]
fn the_same_readings_draw_the_same_desktop_twice() {
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let mut shell = StagedWindow::staged("an afternoon of work", (1280, 800), theme);
    seed_bar(&mut shell);
    let first = shell.instance.root_tree().expect("the desktop's tree");
    shell.exchange();
    let again = shell.instance.root_tree().expect("the desktop's tree");
    assert_eq!(
        again, first,
        "the same readings draw the same desktop, and this one drew two trees"
    );
}

/// What the staged window refused of its app, if it refused anything.
fn refused(shell: &mut StagedWindow) -> Option<String> {
    shell
        .harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|widget| widget.downcast_mut::<tilo_app_window::AppWindow>())
        .and_then(|window| window.failed().map(str::to_owned))
}

/// The window the shell's desktop is shown in takes every batch it is sent, exchange after
/// exchange: a batch that named a node its tree did not have would stand as the error state
/// where the desktop belongs.
#[test]
fn the_window_takes_every_batch_of_the_desktop() {
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let mut shell = StagedWindow::staged("an afternoon of work", (1280, 800), theme);
    assert_eq!(refused(&mut shell), None, "the staged window opened");
    seed_bar(&mut shell);
    assert_eq!(refused(&mut shell), None, "the bar's parts drew");
    for round in 0..3 {
        shell.exchange();
        assert_eq!(
            refused(&mut shell),
            None,
            "the window took the desktop, round {round}"
        );
    }
}

/// What the window made of the desktop, as one tree.
fn composed(shell: &mut StagedWindow) -> Option<String> {
    shell
        .harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|widget| widget.downcast_mut::<tilo_app_window::AppWindow>())
        .and_then(|window| window.composed())
        .map(|tree| format!("{tree:?}"))
}

/// The same readings compose the same window twice: nothing was made anew between the two, so
/// the parts the window holds are the parts it held, and nothing it shows is rebuilt.
#[test]
fn the_same_readings_compose_the_same_window_twice() {
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let mut shell = StagedWindow::staged("an afternoon of work", (1280, 800), theme);
    seed_bar(&mut shell);
    let first = composed(&mut shell).expect("the window composed the desktop");
    shell.exchange();
    let again = composed(&mut shell).expect("the window composed the desktop");
    assert_eq!(
        again, first,
        "the same readings compose the same window, and this one composed two"
    );
}

/// The canvas stands on the page as a region named for what it is: a screen reader says the
/// canvas it is on, and a tool finds it by that name.
#[test]
fn the_canvas_stands_on_the_page_named() {
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let shell = StagedWindow::staged("a canvas of clusters", (1280, 800), theme);
    let composition = shell.harness.composition();
    let mut page = ui::composition::page::Page::new();
    let html = page.render(&composition);
    assert!(
        html.contains("aria-label=\"Canvas\"") || html.contains(">Canvas<"),
        "the page names the canvas: {html}"
    );
}
