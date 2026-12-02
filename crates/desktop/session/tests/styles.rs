//! styles as views of the layout (`docs/designs/app-language/shell.md` §6): every
//! installed package's styles are published on the shell reading, found by the type they draw,
//! and the layout draws the person's chosen one through `show`. A style is a view whose first
//! parameter is the session's layout — the type whose origin is `session.layout` —
//! never a keyword and never a list in code, so a package a person or their agent wrote offers
//! its styles beside the four the shell ships.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use std::time::Duration;

use tilo_compositor::{KeyRepeat, OutputConfig};
use tilo_session::{Options, Session};

const WIDTH: i32 = 1280;
const HEIGHT: i32 = 800;

fn options() -> Options {
    Options {
        presentation: ui::headless::fixture_runner_inputs,
        ..Options::default()
    }
}

/// A session as the shell of a device daemon of the test's own: the styles it lists are the ones
/// the daemon publishes from the device's store.
fn session() -> Session {
    session_with_store(|_| {}).0
}

/// [`session`], and the store its daemon reads: `install` puts a package there before the daemon
/// starts, so the styles it offers are the ones the device's store holds.
fn session_with_store(install: impl FnOnce(&std::path::Path)) -> (Session, std::path::PathBuf) {
    let (mut session, store) = crate::common::on_its_daemon_with_store(
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
        options(),
        install,
    );
    session.compositor().set_key_repeat(KeyRepeat {
        delay: Duration::from_secs(1),
        rate: 0,
    });
    (session, store)
}

/// Run frames until `done` holds.
#[track_caller]
fn until(session: &mut Session, done: impl FnMut(&mut Session) -> bool) {
    crate::common::until(session, "the shell's answer", done);
}

/// Choose the style `style` (`so.tilo.shell:frames`) the way the bar's switch does: the shell's
/// `show_style` action, which every row of its menu runs.
#[track_caller]
fn choose(session: &mut Session, style: &str) {
    crate::common::show_preset(session, style);
}

/// A scratch directory a test writes a style package into, removed when the test ends.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        Self(std::env::temp_dir().join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("the clock")
                .as_nanos()
        )))
    }

    /// The package `source` written as `app.tl` under `name`, built and installed into `store`:
    /// the package id it installed as.
    fn install(&self, name: &str, source: &str, store: &std::path::Path) -> String {
        let dir = self.0.join(name);
        std::fs::create_dir_all(&dir).expect("a directory for the style package");
        std::fs::write(dir.join("app.ids"), "").expect("an empty ids lock");
        std::fs::write(dir.join("app.tl"), source).expect("the style package");
        crate::common::dev_apps::install_package(&dir, store)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// The style `style` (`app:view`) as the session publishes it: whether it loads and why not.
fn style_state(session: &Session, style: &str) -> Option<(bool, String)> {
    crate::common::styles(session)
        .into_iter()
        .find(|found| found.style == style)
        .map(|found| (found.loads, found.reason))
}

/// Step 2 of shell.md §6, "Styles are views": the four styles `so.tilo.shell` ships are views of
/// the layout, published on the shell's reading and listed by their doc lines, and the layout
/// draws the one the person chooses through `show`. Switching keeps the layout.
#[test]
fn the_four_shipped_styles_are_listed_and_drawn() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    // Frames until the shell has drawn its bar: a part reports its placement once it has, and
    // the bar's own style switch names the style the person shows.
    until(&mut session, |session| {
        session
            .accessible_labels()
            .iter()
            .any(|label| label == "Showing Strips")
    });
    // The styles the session read from its store: the shell's own four, each a view of the
    // layout, listed by its doc line.
    let styles = crate::common::styles(&session);
    assert!(!styles.is_empty(), "the layout offers styles: {styles:?}");
    for name in ["strips", "frames", "frameless", "desktop"] {
        let found = styles
            .iter()
            .find(|style| style.style == format!("so.tilo.shell:{name}"))
            .unwrap_or_else(|| panic!("the layout offers the {name} style: {styles:?}"));
        assert!(found.loads, "the shipped {name} style loads");
        assert!(
            !found.line.is_empty(),
            "the {name} style is named: {found:?}"
        );
    }
    // The switch lists them, and choosing one draws that style's own view of the layout.
    assert!(
        !session.shell_parts().is_empty(),
        "the shell stands on its display: {:?}",
        session.shell_parts()
    );
    choose(&mut session, "so.tilo.shell:frames");
    // The canvas is the whole screen: its bar keeps no switch (`canvas.md` §7), so the canvas
    // under a bar that names no style is what says it is shown.
    until(&mut session, |session| crate::common::canvas_shown(session));
}

/// Step 2's part the shell alone cannot show: a style **another** installed package declares
/// is listed by the switch and, chosen, draws the layout.
///
/// The person's own package writes a view taking `shell.Layout` — the layout's type,
/// whose origin is `session.layout` — and nothing else. The session finds it by that type,
/// never by a list in code, and the layout draws the package's own view once it is chosen.
///
/// This fails without the change: before it `Viewing.showing` was a closed `Preset`, so no
/// package could offer a style; and a first cut that read the layout's name only from the
/// package's own `meta.types` never listed a second package's style at all.
#[test]
fn a_style_from_another_installed_package_is_listed_and_draws_the_shell() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The person's own style package, written into a scratch directory and installed into the
    // device's store as any package is: a view of the layout and nothing else, its one line
    // naming it in the switch.
    let scratch = std::env::temp_dir().join(format!(
        "layout-style-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock")
            .as_nanos()
    ));
    let source = scratch.join("styles");
    std::fs::create_dir_all(&source).expect("a directory for the style package");
    std::fs::write(source.join("app.ids"), "").expect("an empty ids lock");
    std::fs::write(
        source.join("app.tl"),
        r#"app atest.timeline "A timeline"

use so.tilo.shell as shell

/// Timeline of the layout
view timeline(a: shell.Layout) {
    ui.Text("Timeline of {a.places.count()} places")
}
"#,
    )
    .expect("the style package");

    let (mut session, _store) = session_with_store(|store| {
        let installed = crate::common::dev_apps::install_package(&source, store);
        assert_eq!(installed, "atest.timeline", "the style package installs");
    });
    until(&mut session, |session| !session.shell_parts().is_empty());
    // The daemon read the store as it started, and published what it holds: the styles it lists
    // now stand with the person's own beside the shell's four.
    until(&mut session, |session| {
        crate::common::styles(session)
            .iter()
            .any(|style| style.style == "atest.timeline:timeline")
    });
    let styles = crate::common::styles(&session);
    let own = styles
        .iter()
        .find(|style| style.style == "atest.timeline:timeline")
        .expect("the person's style is listed");
    assert!(own.loads, "the person's style loads: {own:?}");
    assert_eq!(
        own.line, "Timeline of the layout",
        "listed by its author's doc line"
    );
    // Choosing it is one action on the person's viewing, as the switch runs, and the layout draws
    // the package's own view of the layout: its words stand on the screen. The bar's style
    // menu lists every style by the one name it has everywhere (`style_label`), and the person's
    // own stands beside the shell's four.
    //
    // This style draws only its own words and no bar (`shell.md` §6 lets a style draw what it
    // wills), so once it is chosen the bar's switch is gone: the layout's answer is its own drawn
    // text, not a menu title. Open the bar's style menu, press the person's style, and read the
    // layout's answer.
    let mut since = usize::MAX;
    crate::common::wait_for(&mut session, "the timeline to draw the layout", |session| {
        if session
            .accessible_labels()
            .iter()
            .any(|label| label.starts_with("Timeline of "))
        {
            return Some(());
        }
        if since < 4 {
            since = since.saturating_add(1);
            return None;
        }
        if crate::common::on_screen(session, "Timeline of the layout").is_some() {
            crate::common::press(session, "Timeline of the layout");
        } else if let Some(menu) = crate::common::preset_menu(session) {
            crate::common::press(session, &menu);
        }
        since = 0;
        None
    });
    std::fs::remove_dir_all(&scratch).ok();
}

/// A style package a person or their agent installs while the session runs is listed with no
/// restart: the device's daemon reads its store again when the store moves, and publishes the
/// styles in the person's own workspace, which the session follows.
#[test]
fn a_style_installed_while_the_session_runs_is_listed_without_a_restart() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, store) = session_with_store(|_| {});
    until(&mut session, |session| !session.shell_parts().is_empty());
    until(&mut session, |session| {
        style_state(session, "so.tilo.shell:frames").is_some()
    });
    assert!(
        style_state(&session, "atest.later:later").is_none(),
        "the style is not offered before its package is installed"
    );
    let scratch = Scratch::new("layout-style-later");
    let installed = scratch.install("later", LATER_STYLE, &store);
    assert_eq!(installed, "atest.later", "the style package installs");
    let (loads, reason) = crate::common::wait_for(
        &mut session,
        "the style installed while the session runs to be listed",
        |session| style_state(session, "atest.later:later"),
    );
    assert!(loads, "the installed style loads: {reason}");
}

/// The style the person installs while their session runs.
const LATER_STYLE: &str = r#"app atest.later "A later style"

use so.tilo.shell as shell

/// A later style of the layout
view later(a: shell.Layout) {
    ui.Text("Later: {a.places.count()} places")
}
"#;

/// A style whose package does not load — step 3's failure at the session (`shell.md` §6,
/// "Nothing can lock a person out").
///
/// A module the compiler rejects never reaches the store, so the store's guard is not this
/// path. A package that installs and whose payload the session cannot read is the one that
/// reaches a person's layout: the store's row and the manifest stand, the switch lists the style
/// from the metadata it reads, and the load fails — the layout then shows the built-in strips,
/// says why, and keeps the choice. The runtime's own test names the other half (a package the
/// runtime refuses by name:
/// `tilolang-runtime`'s `a_style_whose_package_does_not_load_draws_a_failed_state_and_is_reported`).
#[test]
fn a_style_whose_package_does_not_load_shows_the_strips_and_a_notice_and_keeps_the_choice() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let scratch = Scratch::new("layout-style-broken");
    let (mut session, _store) = session_with_store(|store| {
        let installed = scratch.install("broken", WORKING_STYLE, store);
        assert_eq!(installed, "atest.broken", "the style package installs");
        // The payload's module is taken away: the store still names the package, the manifest and
        // the row stand, and reading its module fails — what a store holds after a damaged
        // install, and the "does not compile against the installed shell and session" path at the
        // session.
        omit_module(store, "atest.broken");
    });
    until(&mut session, |session| !session.shell_parts().is_empty());
    until(&mut session, |session| {
        style_state(session, "atest.broken:broken").is_some()
    });
    choose(&mut session, "atest.broken:broken");
    let (_, reason) = crate::common::wait_for(
        &mut session,
        "the broken style to be marked not loading",
        |session| style_state(session, "atest.broken:broken").filter(|(loads, _)| !*loads),
    );
    assert!(!reason.is_empty(), "the reason is published: {reason:?}");

    // The person is told: a notice names the style and why.
    until(&mut session, |session| {
        session
            .notices()
            .log()
            .active()
            .iter()
            .any(|notice| notice.title == "Your style could not be shown")
    });
    // The layout shows the built-in strips, not a blank screen: the strips' own dock and bar stand
    // (the broken style draws nothing of the layout), and the bar keeps naming the person's choice
    // because the choice is theirs, never rewritten.
    until(&mut session, |session| {
        let labels = session.accessible_labels();
        labels.iter().any(|label| label == "Dock")
            && labels
                .iter()
                .any(|label| label == "Showing A broken style of the layout")
    });
    // The person's choice is kept as it was: the bar still names the broken style as what the
    // person picked, which the switch reads off `Viewing.style` — never rewritten to Strips.
    let kept = session
        .accessible_labels()
        .into_iter()
        .any(|label| label == "Showing A broken style of the layout");
    assert!(
        kept,
        "the person's choice is kept, never rewritten: {:?}",
        session.accessible_labels()
    );
}

/// The style the broken package held before its module was taken away: a plain style of the
/// layout that compiles and draws against the installed shell.
const WORKING_STYLE: &str = r#"app atest.broken "A broken style"

use so.tilo.shell as shell

/// A broken style of the layout
view broken(a: shell.Layout) {
    ui.Text("Nothing of the kind: {a.places.count()}")
}
"#;

/// Take the installed package `app`'s module's code away, keeping its metadata: the module a
/// store holds after the shell it was compiled against changed under it, so its description
/// still reads and its code exports nothing the runtime wants.
fn omit_module(store: &std::path::Path, app: &str) {
    let catalog = package_store::Catalog::at(store, None);
    let installed = app_catalogue::apps::read_one(&catalog, app)
        .expect("the store reads")
        .expect("the package is installed");
    let path = installed.payload_root.join("app.wasm");
    let wasm = std::fs::read(&path).expect("the installed module reads");
    let stripped = custom_sections_only(&wasm);
    assert!(
        tilolang_tilo::runtime::Meta::from_wasm(&stripped).is_some(),
        "the stripped module still carries its metadata"
    );
    // The store keeps an installed payload read-only, as a view of what it holds: the damage is
    // written under the file's own mode lifted for the write, and the mode is put back, so the
    // store holds what a damaged install leaves whoever runs the test.
    let kept = std::fs::metadata(&path)
        .expect("the installed module's mode reads")
        .permissions();
    let mut writable = kept.clone();
    std::os::unix::fs::PermissionsExt::set_mode(&mut writable, 0o644);
    std::fs::set_permissions(&path, writable).expect("the installed module opens for the write");
    std::fs::write(&path, &stripped).expect("the stripped module is written");
    std::fs::set_permissions(&path, kept).expect("the installed module's mode is put back");
}

/// `wasm`'s header and its custom sections alone: every code, type, export and function
/// section is dropped, so it is a valid module that exports nothing. A tilolang module's
/// metadata rides in a custom section, so the description still reads and the code the runtime
/// checks for is gone — the module "does not compile against" what the runtime holds.
fn custom_sections_only(wasm: &[u8]) -> Vec<u8> {
    fn leb(value: u32, out: &mut Vec<u8>) {
        let mut value = value;
        loop {
            let byte = u8::try_from(value & 0x7f).unwrap_or(0x7f);
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }
    let mut out = wasm.get(..8).unwrap_or_default().to_vec();
    let mut at = 8;
    while at < wasm.len() {
        let id = wasm[at];
        at += 1;
        let (mut size, mut shift) = (0u32, 0u32);
        loop {
            let Some(&byte) = wasm.get(at) else {
                return out;
            };
            at += 1;
            size |= u32::from(byte & 0x7f) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                break;
            }
        }
        let end = at.saturating_add(size as usize);
        let Some(body) = wasm.get(at..end) else {
            return out;
        };
        if id == 0 {
            out.push(0);
            leb(size, &mut out);
            out.extend_from_slice(body);
        }
        at = end;
    }
    out
}

/// A style that loads and then traps when it runs: a division by a count of nothing, which the
/// runtime refuses in the middle of the first frame.
const TRAPPING: &str = r#"app atest.trapping "A trappng style"

use so.tilo.shell as shell

/// A trapping style of the layout
view trapping(a: shell.Layout) {
    let places = a.places.count()
    ui.Text("at {places / 0} places")
}
"#;

#[test]
fn a_style_whose_view_traps_shows_the_strips_and_a_notice() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let scratch = Scratch::new("layout-style-trapping");
    let (mut session, _store) = session_with_store(|store| {
        let installed = scratch.install("trapping", TRAPPING, store);
        assert_eq!(installed, "atest.trapping", "the style package installs");
    });
    until(&mut session, |session| !session.shell_parts().is_empty());
    until(&mut session, |session| {
        style_state(session, "atest.trapping:trapping").is_some()
    });
    choose(&mut session, "atest.trapping:trapping");
    let (_, reason) = crate::common::wait_for(
        &mut session,
        "the trapping style to be marked not loading",
        |session| style_state(session, "atest.trapping:trapping").filter(|(loads, _)| !*loads),
    );
    assert!(
        reason.contains("trap") || reason.contains("divide"),
        "the reason is the trap the view drew: {reason:?}"
    );
    until(&mut session, |session| {
        session
            .notices()
            .log()
            .active()
            .iter()
            .any(|notice| notice.title == "Your style could not be shown")
    });
    until(&mut session, |session| {
        let labels = session.accessible_labels();
        labels.iter().any(|label| label == "Dock")
            && labels
                .iter()
                .any(|label| label == "Showing A trapping style of the layout")
    });
}

/// A style that failed and is installed again fixed draws again with no restart: the layout
/// returns to it as soon as its package loads (`shell.md` §6).
#[test]
fn a_fixed_style_package_brings_the_style_back_live() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let scratch = Scratch::new("layout-style-fixed");
    let (mut session, store) = session_with_store(|store| {
        let installed = scratch.install("fixed", TRAPPING, store);
        assert_eq!(installed, "atest.trapping", "the style package installs");
    });
    until(&mut session, |session| !session.shell_parts().is_empty());
    until(&mut session, |session| {
        style_state(session, "atest.trapping:trapping").is_some()
    });
    choose(&mut session, "atest.trapping:trapping");
    crate::common::wait_for(
        &mut session,
        "the trapping style to be marked not loading",
        |session| style_state(session, "atest.trapping:trapping").filter(|(loads, _)| !*loads),
    );
    // The same package, fixed and installed again: the store moved, the session read it again,
    // and the shell loads the fixed package. The layout returns to the style with no restart.
    let fixed = scratch.install("fixed-again", WORKING, &store);
    assert_eq!(
        fixed, "atest.trapping",
        "the fixed package installs as the same app"
    );
    until(&mut session, |session| {
        style_state(session, "atest.trapping:trapping") == Some((true, String::new()))
    });
    until(&mut session, |session| {
        session
            .accessible_labels()
            .iter()
            .any(|label| label.starts_with("A working style"))
    });
}

/// The trapping style's package after its fix: a plain sentence, no trap.
const WORKING: &str = r#"app atest.trapping "A working style"

use so.tilo.shell as shell

/// A working style of the layout
view trapping(a: shell.Layout) {
    ui.Text("A working style, {a.places.count()} places")
}
"#;

/// A style chosen by an assistive technology's named press — the route `Session::press_action`,
/// `tilo-control click` and a screen reader's activation take — draws within a frame or two, not
/// at whatever next wakes the shell.
///
/// This fails without the fix: the named press set no input on the shell's part, so the part took
/// the change into its record but never ran its turn for it, and the layout kept drawing the style
/// the person left until the clock's minute woke it (25 s to a minute of wall time in a live
/// session). A press of the pointer sets the part's input and always drew at once, which is why
/// only the named route was slow.
#[test]
fn a_style_chosen_by_a_named_press_draws_within_a_frame_or_two() {
    use ui::window_targets::TargetAction;
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    until(&mut session, |session| {
        session
            .accessible_labels()
            .iter()
            .any(|label| label == "Showing Strips")
    });
    // Let the layout rest, so the press is the only thing that may wake it.
    for _ in 0..30 {
        session.step(Duration::from_millis(16)).expect("step");
    }
    // Open the bar's style menu by name, as an assistive technology's user does.
    session
        .press_action(
            "Showing Strips",
            TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .expect("the style menu opens");
    for _ in 0..4 {
        session.step(Duration::from_millis(16)).expect("step");
    }
    // Press the Frames row by name, and see what the next frames draw.
    session
        .press_action(
            "Frames",
            TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .expect("the Frames row is pressed");
    let mut frames = 0;
    for _ in 0..3 {
        session.step(Duration::from_millis(16)).expect("step");
        frames += 1;
    }
    let labels = session.accessible_labels();
    assert!(
        crate::common::canvas_shown(&session),
        "the layout shows the style a named press chose, within {frames} frames: {labels:?}"
    );
}

/// Step 4 of shell.md §6, "Two ways to change a layout", without an agent: the layouttop style's
/// dock rides the foot, and the style's own action `dock_on` — the one its settings control
/// runs — moves it to the leading edge, and the layout draws the dock there. The settings are the
/// style's own plain tilolang state with defaults, changed by typed actions, and the change
/// applies live.
///
/// This fails without the change: before it the desktop had no settings view of its own and no
/// entry opened one from the layout, so a person could not change where the layouttop's dock rides
/// from the place they pick the style.
#[test]
fn the_desktops_dock_edge_setting_moves_the_dock() {
    let _settled = tilo_ui_base::motion::testing::settled();
    crate::common::app_store();
    let root = crate::common::private_home();
    let mut session = crate::common::seeded_session(root.path());
    until(&mut session, |session| {
        crate::common::preset_menu(session).is_some()
    });
    // The layouttop, by the style switch's own action: `show_style` names the view the layout draws
    // (`Viewing.style`), through the shell's API as the switch's row runs. The desktop's own
    // bar drops the style menu, so a press on the bar cannot pick it back.
    let mut repl = crate::common::Api::open(&mut session, root.path());
    let (answer, failed) = repl.run(
        &mut session,
        "shell.show_style(shell.viewing, style: \"so.tilo.shell:desktop\")",
    );
    assert!(!failed, "the layout shows the layouttop: {answer}");
    until(&mut session, |session| {
        crate::common::preset_menu(session).is_none()
    });
    // The dock rides the foot before the setting: its control stands across the bottom edge.
    let before = crate::common::wait_for(&mut session, "the dock on the foot", |session| {
        crate::common::on_screen(session, "Dock")
    });
    assert!(
        before.1 > f64::from(HEIGHT) / 2.0,
        "the dock rides the foot first: {before:?}"
    );
    // The style's own setting, the action its settings control runs: the dock to the leading
    // edge, through the shell's record the layout reads.
    session
        .run_shell_action("dock_on", vec![serde_json::json!("left")])
        .unwrap_or_else(|why| panic!("the dock moves to the leading edge: {why}"));
    let after = crate::common::wait_for(&mut session, "the dock on the leading edge", |session| {
        let held = crate::common::on_screen(session, "Dock")?;
        (held.0 < f64::from(WIDTH) / 4.0).then_some(held)
    });
    assert!(
        after.0 < f64::from(WIDTH) / 4.0,
        "the dock stands on the leading edge after the setting: {after:?}"
    );
}

/// Step 4's third part (`shell.md` §6, "Agents make styles with the same commands a person
/// types"): the settings and the switch are ordinary actions the REPL — the person typing what
/// the agent would — calls by the same names, so it switches to the desktop and moves its dock
/// to the leading edge with the calls a Settings control runs, and the layout draws it there.
///
/// This fails without the change: the settings were reached only through the shell's own
/// `run_shell_action` (a test's own hook, not a broker action every caller has), so the REPL
/// could switch the style but not change what the style shows.
#[test]
fn the_repl_moves_the_desktops_dock_by_the_styles_own_action() {
    let _settled = tilo_ui_base::motion::testing::settled();
    crate::common::app_store();
    let root = crate::common::private_home();
    let mut session = crate::common::seeded_session(root.path());
    until(&mut session, |session| {
        crate::common::preset_menu(session).is_some()
    });
    let mut repl = crate::common::Api::open(&mut session, root.path());
    // The desktop, through the REPL's own API: the style is a view of the layout and the
    // switch is `show_style`, an action of the person's viewing record.
    let (answer, failed) = repl.run(
        &mut session,
        "shell.show_style(shell.viewing, style: \"so.tilo.shell:desktop\")",
    );
    assert!(!failed, "the REPL shows the desktop: {answer}");
    until(&mut session, |session| {
        crate::common::preset_menu(session).is_none()
    });
    let before = crate::common::wait_for(&mut session, "the dock on the foot", |session| {
        crate::common::on_screen(session, "Dock")
    });
    assert!(
        before.1 > f64::from(HEIGHT) / 2.0,
        "the dock rides the foot: {before:?}"
    );
    // The style's own setting, as the person types what the agent would: the dock to the
    // leading edge.
    let (answer, failed) = repl.run(
        &mut session,
        "shell.dock_on(shell.shell, edge: shell.Edge.left)",
    );
    assert!(!failed, "the REPL moves the dock: {answer}");
    let after = crate::common::wait_for(&mut session, "the dock on the leading edge", |session| {
        let held = crate::common::on_screen(session, "Dock")?;
        (held.0 < f64::from(WIDTH) / 4.0).then_some(held.0)
    });
    assert!(
        after < f64::from(WIDTH) / 4.0,
        "the dock stands on the leading edge after the REPL's call: {after}"
    );
}
