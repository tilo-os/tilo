//! Captures of the shell's questions, in both themes: the confirm for the scenario "a press that
//! needs a yes", standing beside the Share button in the Notes window; a send that leaves the
//! system, its keyboard on the way out; and a question nothing here started, its keyboard on
//! declining it. The scenario is staged in the shell's own package by the instance that sends its
//! desktop to the window, the same staging the shell's other tests read the scenario from.

#![cfg(target_os = "linux")]

use tilolang_runtime::Value;

use crate::fixtures::browse_reading;
use crate::fixtures::given;
use crate::fixtures::set_reading;
use crate::fixtures::texts_walked as texts;
use crate::shell_staged::StagedWindow;

/// The scenario staged: Notes' Share, pressed at its button in its window, waits for Ada.
const SCENARIO: &str = "a press that needs a yes";

/// The scenario staged: Mail's Send, pressed at its button in the letter's window, waits for
/// Ada, and nothing of it leaves before her yes.
const SEND: &str = "a send that needs a yes";

/// The scenario staged: Notes' Import waits for Ada, and the folder the session read for it is
/// what she chooses in.
const FILE: &str = "an app asks for a file";

/// The directory a capture is written to: beside the test's built binary, as the other shots
/// are, since a source tree read from a test may be read-only.
fn captures() -> std::path::PathBuf {
    std::env::current_exe()
        .expect("the test's binary")
        .parent()
        .expect("its directory")
        .parent()
        .expect("the profile's directory")
        .parent()
        .expect("the build's directory")
        .join("asking-at-press-shot")
}

/// The shell's desktop as its scenario "a press that needs a yes" stages it, in both themes, saved
/// beside `out`.
#[test]
fn a_press_that_needs_a_yes_in_both_themes() {
    let mut dark = tilo_ui_base::Theme::dark();
    dark.reduce_motion = true;
    let mut shell = StagedWindow::staged(SCENARIO, (1280, 800), dark);
    // The confirm is what the capture is of: it stands at the press, showing whom the call would
    // give the note to, in the tree the window is sent.
    let tree = shell.instance.root_tree().expect("the window's tree");
    let [confirm] = tree.of_kind("ui.Popover")[..] else {
        panic!("one confirm stands at the press: {tree:#?}");
    };
    assert_eq!(
        given(confirm.props.get("anchor")),
        Some(&Value::List(vec![
            Value::Float(592.0),
            Value::Float(196.0),
            Value::Float(96.0),
            Value::Float(32.0)
        ])),
        "beside the control of the window the press answered, never over it"
    );
    let shown = texts(confirm);
    for fact in ["Mia Clayton", "Can edit"] {
        assert!(
            shown.iter().any(|text| text.contains(fact)),
            "the confirm shows what the call would do ({fact}): {shown:?}"
        );
    }

    capture(&mut shell, "asking-at-press");
}

/// A send that leaves the system, in both themes: its question stands beside the Send button in
/// the letter's window, and it promises no Shift that would skip it.
#[test]
fn a_send_that_needs_a_yes_in_both_themes() {
    let mut dark = tilo_ui_base::Theme::dark();
    dark.reduce_motion = true;
    let mut shell = StagedWindow::staged(SEND, (1280, 800), dark);
    let tree = shell.instance.root_tree().expect("the window's tree");
    let [confirm] = tree.of_kind("ui.Popover")[..] else {
        panic!("one question stands beside the Send: {tree:#?}");
    };
    assert_eq!(
        given(confirm.props.get("anchor")),
        Some(&Value::List(vec![
            Value::Float(858.0),
            Value::Float(644.0),
            Value::Float(88.0),
            Value::Float(32.0)
        ])),
        "beside the Send button the person pressed"
    );
    assert_eq!(
        shell.holds_keyboard().as_deref(),
        Some("Don't allow"),
        "Enter must never send what nothing here can take back"
    );
    capture(&mut shell, "asking-at-send");
}

/// The shell's desktop as its scenario "a call that writes another record" stages it, in both
/// themes: a question no press here started, whose keyboard starts on declining it.
#[test]
fn a_question_nothing_here_started_in_both_themes() {
    let mut dark = tilo_ui_base::Theme::dark();
    dark.reduce_motion = true;
    let mut shell = StagedWindow::staged("a call that writes another record", (1280, 800), dark);
    assert_eq!(
        shell.holds_keyboard().as_deref(),
        Some("Don't allow"),
        "nothing here started the call, so the keyboard starts on declining it"
    );
    capture(&mut shell, "asked-unpressed");
}

/// An app asks the person for a file, in both themes: the card shows the session's folder in the
/// system's picker, its list and places between the question's words and its way out.
#[test]
fn a_file_question_in_both_themes() {
    let mut dark = tilo_ui_base::Theme::dark();
    dark.reduce_motion = true;
    let mut shell = StagedWindow::staged(FILE, (1280, 800), dark);
    let host = shell.instance.host().expect("the shell's host");
    set_reading(
        &host,
        "desktop:browse",
        &browse_reading("studio/invocations/files-1", ""),
    );
    shell.exchange();
    let tree = shell.instance.root_tree().expect("the window's tree");
    let shown = texts(&tree);
    for text in ["Import Markdown", "Notes", "Drafts", "Plan.md", "media"] {
        assert!(
            shown
                .iter()
                .any(|drawn| drawn == text || drawn.contains(text)),
            "the card shows the question and its folder ({text}): {shown:?}"
        );
    }
    capture(&mut shell, "asking-at-file");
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
