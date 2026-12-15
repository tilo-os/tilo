//! What the launcher opens for the Shell app: the shell's own settings, not the view that draws
//! the whole desktop. The shell's first root is its `Layout`, whose default view is `shell_view`
//! and draws the screen; opened as a window, that view draws the desktop inside itself, and the
//! place that stands for the window can never map inside the app, so its well stays the loading
//! placeholder instead of a shell a person can change.

use crate::common::me;
use tilolang_tilo::host::Host;

/// The shell's package, as every host runs it.
const SHELL: &str = "so.tilo.shell";

/// The view a launcher opens for the Shell app: the shell's settings, over its own `Shell` root,
/// never the `Layout`'s screen view.
#[test]
fn the_launcher_opens_the_shells_settings_not_the_screen() {
    let host = Host::new(me(), || None).expect("a host");
    // The packages the shell's module uses: the device's records and the session's actions.
    let platform = tilolang_tilo::platform::platform_packages().expect("the platform's packages");
    for app in [
        tilolang_tilo::platform::DEVICE_APP,
        tilolang_tilo::platform::SESSION_APP,
    ] {
        let meta = platform
            .iter()
            .find(|meta| meta.app == app)
            .unwrap_or_else(|| panic!("the platform publishes {app}"))
            .clone();
        host.runtime()
            .load_foreign(meta)
            .unwrap_or_else(|why| panic!("{app}: {why}"));
    }
    let compiled = tilolang_tilo::shell::compile().unwrap_or_else(|why| panic!("{why}"));
    let shell = compiled.last().expect("the shell's package");
    host.load_compiled(shell)
        .unwrap_or_else(|why| panic!("the shell: {why}"));

    let package = host.package(SHELL).expect("the shell's package");
    // The meta names each view by its id, so the test finds the two by the names they declare.
    let view_named = |name: &str| {
        package
            .meta
            .views
            .iter()
            .find(|view| view.name == name)
            .unwrap_or_else(|| panic!("the shell declares `{name}`"))
            .id
            .clone()
    };
    let screen = view_named("shell_view");
    let settings = view_named("shell_settings");
    let (view, root) = package.main().expect("the view a launcher opens");
    assert_ne!(
        view, screen,
        "the launcher opens the shell's `shell_view` over `{root}`: that view draws the whole \
         desktop inside the window, and the place that stands for the window can never map inside \
         the app, so its well stays the loading placeholder."
    );
    assert_eq!(
        view, settings,
        "the launcher opens the shell over `{root}` with `{view}`; the Shell app's window must show \
         its settings, the view a person changes their shell with."
    );
}

/// A page of the workspace's desktop shows the shell's whole screen, never the settings its
/// window opens: the page replaces a person's display, and the shell's screen view draws it.
#[test]
fn a_page_of_the_shell_shows_its_screen_not_its_window() {
    let host = Host::new(me(), || None).expect("a host");
    let platform = tilolang_tilo::platform::platform_packages().expect("the platform's packages");
    for app in [
        tilolang_tilo::platform::DEVICE_APP,
        tilolang_tilo::platform::SESSION_APP,
    ] {
        let meta = platform
            .iter()
            .find(|meta| meta.app == app)
            .unwrap_or_else(|| panic!("the platform publishes {app}"))
            .clone();
        host.runtime()
            .load_foreign(meta)
            .unwrap_or_else(|why| panic!("{app}: {why}"));
    }
    let compiled = tilolang_tilo::shell::compile().unwrap_or_else(|why| panic!("{why}"));
    let shell = compiled.last().expect("the shell's package");
    host.load_compiled(shell)
        .unwrap_or_else(|why| panic!("the shell: {why}"));

    let package = host.package(SHELL).expect("the shell's package");
    let view_named = |name: &str| {
        package
            .meta
            .views
            .iter()
            .find(|view| view.name == name)
            .unwrap_or_else(|| panic!("the shell declares `{name}`"))
            .id
            .clone()
    };
    let (view, root) = package.page().expect("the view a page of the shell shows");
    assert_eq!(
        view,
        view_named("shell_view"),
        "a page of the workspace's desktop shows the shell's `shell_view` over `{root}`: it \
         replaces the person's display, and the settings its window opens are no desktop."
    );
    assert_eq!(
        root,
        package.root_type("layout").expect("the layout root"),
        "the shell's screen draws the person's layout"
    );
}
