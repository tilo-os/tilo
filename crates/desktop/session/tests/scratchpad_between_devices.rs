//! One workspace, one note, two members' devices: the words typed into Scratchpad on the first
//! member's laptop arrive in the window open on the other member's, with the typist's caret, and
//! each sees the other's caret move; the second member's undo takes back only the word they
//! typed after them; and the note's history names each member's words as theirs.
//!
//! Both devices are real sessions, joined to one workspace a site serves, each running the
//! installed Scratchpad: the note is the workspace's record, so this is the path a person takes
//! when they type on one device and look at the other.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the devices live until their \
              sessions end"
)]

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::people::{Device, show, two_people_at_a_site_carrying};

/// The app both devices have installed and open.
const SCRATCHPAD: &str = tilo_app_id::apps::SCRATCHPAD;
/// What the first member types: one line, so a caret at its start and its end stand apart.
const TYPED: &str = "Bread, milk and the tall blue candle";
/// What the second member types after those words arrive, and one undo takes back.
const ANSWERED: &str = "later";
/// How much a channel may differ before a pixel counts as drawn again (antialiasing moves an
/// edge by a step or two without anything having happened).
const DRAWN: u8 = 8;

/// The note as `device` reads it through the record API every reader of the workspace uses: the
/// app's one record holding a body, or `None` while the device answers no reading of it yet.
#[track_caller]
fn note_reading(device: &Device, workspace: &str) -> Option<Value> {
    let note = note_id(device)?;
    let read = match device.read(workspace, (SCRATCHPAD, &note), None, Some(1_000)) {
        Ok(read) => read,
        // A device busy taking in what just arrived answers a later read: the waits that call
        // this ask again until their deadline, and say what they read last.
        Err(tilo_actions::remote::ActionCallError::Unanswered) => return None,
        Err(error) => panic!("{} reads the note {note}: {error}", device.label),
    };
    read["records"].as_array()?.first().cloned()
}

/// The note `device`'s window shows, by its record's id (`root-<type>`): what its controls name
/// as what they edit (`tl:<app>:root-<type>…`); `None` while the window shows none.
fn note_id(device: &Device) -> Option<String> {
    let bound = format!("tl:{SCRATCHPAD}:");
    let answer = device.ask(&json!({"op": "list_targets"}));
    answer["targets"].as_array()?.iter().find_map(|target| {
        let path = target["identity"].as_str()?.strip_prefix(&bound)?;
        let root: String = path
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
            .collect();
        root.starts_with("root-").then_some(root)
    })
}

/// The words of a rich text as a reading holds it: its blocks' text, one block to a line.
fn words(body: &Value) -> String {
    fn blocks(of: &Value, into: &mut Vec<String>) {
        for block in of.as_array().into_iter().flatten() {
            into.push(block["text"].as_str().unwrap_or_default().to_owned());
            blocks(&block["children"], into);
        }
    }
    if let Some(text) = body.as_str() {
        return text.to_owned();
    }
    let mut lines = Vec::new();
    blocks(&body["blocks"], &mut lines);
    lines.join("\n")
}

/// The note as the app on `device` reads it: its body, the words its window draws.
fn note_text(device: &Device, workspace: &str) -> Option<String> {
    note_reading(device, workspace).map(|record| words(&record["value"]["body"]))
}

/// Wait until the app on `device` reads exactly `wanted`.
#[track_caller]
fn wait_for_text(device: &Device, workspace: &str, wanted: &str) -> String {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let read = note_text(device, workspace);
        if read.as_deref() == Some(wanted) {
            return wanted.to_owned();
        }
        assert!(
            Instant::now() < deadline,
            "{}'s Scratchpad never read {wanted:?}; it read {read:?}\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Wait until the app on `device` reads words holding `wanted`, and answer what it read.
#[track_caller]
fn wait_for_words(device: &Device, workspace: &str, wanted: &str) -> String {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let read = note_text(device, workspace).unwrap_or_default();
        if read.contains(wanted) {
            return read;
        }
        assert!(
            Instant::now() < deadline,
            "{}'s Scratchpad never read {wanted:?}; it read {read:?}\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Where the note's editor stands on `device`'s screen, as the window describes it once it has
/// drawn the note: a window just opened lists its controls before its first frame of the note.
#[track_caller]
fn editor_rect(device: &Device) -> [f64; 4] {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let answer = device.ask(&json!({"op": "list_targets"}));
        let targets = answer["targets"]
            .as_array()
            .unwrap_or_else(|| panic!("{} lists its controls: {answer}", device.label));
        // The note's editor is the window's one control bound to the note: the window names it
        // by what it edits, the note's body.
        let bound = format!("tl:{SCRATCHPAD}:");
        let editor = targets.iter().find(|target| {
            target["identity"]
                .as_str()
                .is_some_and(|identity| identity.starts_with(&bound))
        });
        if let Some(editor) = editor {
            let rect = editor["rect"]
                .as_array()
                .filter(|rect| rect.len() == 4)
                .unwrap_or_else(|| panic!("{}'s editor has a rect: {editor}", device.label));
            return [0_usize, 1, 2, 3].map(|at| {
                rect[at].as_f64().unwrap_or_else(|| {
                    panic!("{}'s editor rect is numbers: {editor}", device.label)
                })
            });
        }
        assert!(
            Instant::now() < deadline,
            "{} shows no note editor: {targets:?}\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Put the caret in the note's editor on `device`, as a person pressing in it does.
#[track_caller]
fn press_in_the_note(device: &Device) {
    let [x, y, width, height] = editor_rect(device);
    let answer = device.ask(&json!({
        "op": "click_at",
        "x": x + width / 2.0,
        "y": y + height / 2.0,
    }));
    assert!(
        answer.get("err").is_none(),
        "{} presses in its note: {answer}\n{}",
        device.label,
        device.diagnostic()
    );
}

/// Press the key `key` on `device`, as the person at its keyboard does.
#[track_caller]
fn press_key(device: &Device, key: &str) {
    let answer = device.ask(&json!({"op": "key", "key": key}));
    assert!(
        answer.get("err").is_none(),
        "{} presses {key}: {answer}\n{}",
        device.label,
        device.diagnostic()
    );
}

/// Take back the last change `device`'s open app made, through the undo its window bar and its
/// shortcut reach.
#[track_caller]
fn undo(device: &Device) {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        if let Some(target) = device.offered("tilo.host:edit", "undo") {
            let answer = device.act_wait(&target, &json!({}));
            assert!(
                answer.get("err").is_none(),
                "{} takes back its word: {answer}\n{}",
                device.label,
                device.diagnostic()
            );
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{} never offered undo after typing\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// One version of the note as its history lists it: who made it (`actor`, `by`), the action it
/// was (`verb`), its change (`change`), and for an undo the changes it took back (`takes_back`).
type Step = Value;

/// Whether the member whose key is `member` (hex) made `step`: the member the change names as its
/// author, or the one its version is listed by.
fn by(step: &Step, member: &str) -> bool {
    ["actor", "by"].iter().any(|key| {
        step.get(*key)
            .is_some_and(|who| who.to_string().contains(member))
    })
}

/// Whether `step` is words typed into the note, not an undo of them.
fn is_typing(step: &Step) -> bool {
    step.get("takes_back").is_none()
        && step["verb"]
            .as_str()
            .is_some_and(|verb| verb.starts_with("edit"))
}

/// The note's versions as `device`'s history lists them to the person looking at it, oldest
/// first, through the history action every app's record publishes.
#[track_caller]
fn history(device: &Device) -> Vec<Step> {
    let answer = device.app_act(SCRATCHPAD, "history", &json!({"last": 200}));
    answer
        .pointer("/update/output/value/versions")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("{} lists the note's history: {answer}", device.label))
        .clone()
}

/// Wait until `device`'s history of the note lists words `member` typed.
#[track_caller]
fn wait_for_typing_by(device: &Device, member: &str) -> Vec<Step> {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let steps = history(device);
        if steps.iter().any(|step| by(step, member) && is_typing(step)) {
            return steps;
        }
        assert!(
            Instant::now() < deadline,
            "{}'s history never lists the words {member} typed: {steps:#?}\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A picture of `device`'s screen, kept at `path`.
#[track_caller]
fn snapshot(device: &Device, path: &Path) {
    let answer = device.ask(&json!({"op": "snapshot", "path": path.display().to_string()}));
    assert!(
        answer.get("err").is_none(),
        "{} takes a picture: {answer}\n{}",
        device.label,
        device.diagnostic()
    );
}

/// The pixels of the picture at `path`.
#[track_caller]
fn pixels(path: &Path) -> image::RgbaImage {
    image::open(path)
        .unwrap_or_else(|error| panic!("{} reads: {error}", path.display()))
        .to_rgba8()
}

/// Wait until `device` draws the note's editor region twice the same, and answer that picture:
/// what the note looks like once nothing in it is moving.
#[track_caller]
fn rest_within(device: &Device, home: &Path, rect: [f64; 4]) -> image::RgbaImage {
    let deadline = tilo_test_env::hang_deadline();
    let picture = home.join("screen.png");
    let mut last: Option<image::RgbaImage> = None;
    loop {
        snapshot(device, &picture);
        let frame = pixels(&picture);
        if last
            .as_ref()
            .is_some_and(|last| changed_in(last, &frame, rect) == 0)
        {
            let _ = std::fs::remove_file(&picture);
            return frame;
        }
        last = Some(frame);
        assert!(
            Instant::now() < deadline,
            "{}'s note never came to rest\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// Wait until `rect`, part of the note's editor on `device`, is drawn differently from `before`,
/// and answer the picture that shows it.
#[track_caller]
fn wait_for_the_note_to_change(
    device: &Device,
    home: &Path,
    before: &image::RgbaImage,
    rect: [f64; 4],
    what: &str,
) -> image::RgbaImage {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let frame = rest_within(device, home, rect);
        if changed_in(before, &frame, rect) > 0 {
            return frame;
        }
        assert!(
            Instant::now() < deadline,
            "{}'s note never drew {what}\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// How many pixels of `rect` differ between the two pictures.
fn changed_in(a: &image::RgbaImage, b: &image::RgbaImage, rect: [f64; 4]) -> usize {
    let x0 = rect[0].max(0.0) as u32;
    let y0 = rect[1].max(0.0) as u32;
    let x1 = ((rect[0] + rect[2]).max(0.0) as u32).min(a.width());
    let y1 = ((rect[1] + rect[3]).max(0.0) as u32).min(a.height());
    let mut changed = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = a.get_pixel(x, y).0;
            let q = b.get_pixel(x, y).0;
            if p.iter().zip(q.iter()).any(|(p, q)| p.abs_diff(*q) > DRAWN) {
                changed += 1;
            }
        }
    }
    changed
}

#[test]
fn an_edit_on_one_members_note_reaches_the_other_with_its_caret_and_history() {
    let (site, ada, bob, first, second) =
        two_people_at_a_site_carrying(&[], super::common::people::Device::install_scratchpad);
    let ada_hex = hex::encode(ada.public);
    let bob_hex = hex::encode(bob.public);
    show(&first, &site);
    show(&second, &site);
    first.open_with(&second, SCRATCHPAD);

    // The note starts empty on both devices: nobody has written it yet.
    let opened = note_text(&first, &site.workspace);
    assert!(
        opened.as_deref().is_none_or(str::is_empty),
        "{} opens an empty note, not {opened:?}\n{}",
        first.label,
        first.diagnostic()
    );

    // Typed on the first device, through its own editor.
    press_in_the_note(&first);
    first.type_text(TYPED);
    wait_for_text(&first, &site.workspace, TYPED);

    // The other's open note shows the same words: the record reached its device, and its app
    // merged the changes into its own document.
    assert_eq!(wait_for_text(&second, &site.workspace, TYPED), TYPED);

    // The second device's history lists the words as the first member's: they typed them.
    wait_for_typing_by(&second, &ada_hex);

    // The first member's caret arrives on the second device: it is drawn in the note at rest,
    // moves when they move it, and moves again, while the words stay the ones already read.
    let home = crate::common::private_home();
    let note_on_second = editor_rect(&second);
    let rest = rest_within(&second, home.path(), note_on_second);
    press_key(&first, "Home");
    let at_start = wait_for_the_note_to_change(
        &second,
        home.path(),
        &rest,
        note_on_second,
        "the first's caret",
    );
    press_key(&first, "End");
    let at_end = wait_for_the_note_to_change(
        &second,
        home.path(),
        &at_start,
        note_on_second,
        "the caret move along it",
    );
    assert_ne!(
        changed_in(&at_start, &at_end, note_on_second),
        0,
        "the caret moved with the first member, so it is theirs and it is here"
    );
    assert_eq!(
        note_text(&second, &site.workspace).as_deref(),
        Some(TYPED),
        "the caret moved and no word did\n{}",
        second.diagnostic()
    );

    // And the other way: the second member's caret arrives on the first device and moves with
    // them. Only the note's start is read there, where the second member's caret goes: the first
    // member's own caret stands at its end.
    let start_on_first = {
        let [x, y, width, height] = editor_rect(&first);
        [x, y, width * 0.4, height]
    };
    let rest = rest_within(&first, home.path(), start_on_first);
    press_in_the_note(&second);
    press_key(&second, "Home");
    let at_start = wait_for_the_note_to_change(
        &first,
        home.path(),
        &rest,
        start_on_first,
        "the second's caret",
    );
    for _ in 0..3 {
        press_key(&second, "ArrowRight");
    }
    let along = wait_for_the_note_to_change(
        &first,
        home.path(),
        &at_start,
        start_on_first,
        "the second's caret move along it",
    );
    assert_ne!(
        changed_in(&at_start, &along, start_on_first),
        0,
        "the caret moved with the second member, so it is theirs and it is here"
    );
    assert_eq!(
        note_text(&first, &site.workspace).as_deref(),
        Some(TYPED),
        "the caret moved and no word did\n{}",
        first.diagnostic()
    );

    // The second member types their own word after the first's, at their own caret.
    press_in_the_note(&second);
    second.type_text(ANSWERED);
    let both = wait_for_words(&second, &site.workspace, ANSWERED);
    assert_eq!(
        wait_for_text(&first, &site.workspace, &both),
        both,
        "the first reads what the second typed"
    );

    // One undo takes back the second's word, and only that: both devices read the first's words
    // again.
    undo(&second);
    wait_for_text(&second, &site.workspace, TYPED);
    wait_for_text(&first, &site.workspace, TYPED);

    // The second device's history still lists the first member's words as theirs, and the undo
    // as the second member's, taking back only words the second member typed.
    let steps = history(&second);
    assert!(
        steps
            .iter()
            .any(|step| by(step, &ada_hex) && is_typing(step)),
        "the second's history still lists the first's words as theirs: {steps:#?}"
    );
    let undo_step = steps
        .iter()
        .find(|step| step.get("takes_back").is_some() && by(step, &bob_hex))
        .unwrap_or_else(|| panic!("the second's history lists its undo as its own: {steps:#?}"));
    let undone: Vec<&str> = undo_step["takes_back"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let taken_back: Vec<&Step> = steps
        .iter()
        .filter(|step| {
            step["change"]
                .as_str()
                .is_some_and(|change| undone.contains(&change))
        })
        .collect();
    assert!(
        !undone.is_empty() && taken_back.len() == undone.len(),
        "the undo names the steps it took back, each listed: {undo_step:#?}\n{steps:#?}"
    );
    for step in taken_back {
        assert!(
            by(step, &bob_hex),
            "the undo took back only the second member's words: {step:#?}"
        );
    }
}
