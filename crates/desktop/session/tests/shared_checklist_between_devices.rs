//! One workspace, one checklist, two members' devices: a tilolang app keeps its state in the
//! workspace, so the item the first member adds and the title they type arrive in the window
//! open on the other member's laptop, with the typist's caret, and each sees the other's caret
//! move; both members typing in one title at once merge their words; the first member's undo takes
//! back only their own step; and the checklist's history on the second device names each edit by
//! the member who made it.
//!
//! Both devices are real sessions, joined to one workspace a site serves, each running the
//! installed Shared Checklist example package: the checklist is the workspace's record, so this is the
//! path a person takes when they add a thing on one device and look at the other.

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

use crate::common::people::{Device, SHARED_CHECKLIST, show, two_people_at_a_site_carrying};

/// The ids the example declares its types, fields and actions by.
const IDS: &str = include_str!("../../../../examples/apps/shared-checklist/app.ids");

/// The id the example declares `name` by (`Item.title`, `add@Checklist`).
fn declared(name: &str) -> &'static str {
    IDS.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(" = "))
        .unwrap_or_else(|| panic!("the example declares {name}"))
        .trim()
}

/// The item both devices read, and what the first member types after it.
const ADDED: &str = "Buy milk";
/// What the first member types into the item's title, after those words arrive.
const TYPED: &str = " and bread";
/// What each member types while both hold the same title, at their own carets: one at its start,
/// the other at its end, so the two words meet character by character.
const AT_START: &str = "Oat ";
const AT_END: &str = " today";
/// How much a channel may differ before a pixel counts as drawn again (antialiasing moves an edge
/// by a step or two without anything having happened).
const DRAWN: u8 = 8;

/// The title of the item `item` as `device`'s workspace service keeps it, the words its window
/// draws; `None` while the item has not reached the device.
#[track_caller]
fn title_on(device: &Device, workspace: &str, item: &str) -> Option<String> {
    let read = match device.read(workspace, (SHARED_CHECKLIST, item), None, Some(1_000)) {
        Ok(read) => read,
        // A device busy taking in what just arrived answers a later read: the waits that call
        // this ask again until their deadline, and say what they read last.
        Err(tilo_actions::remote::ActionCallError::Unanswered) => return None,
        Err(error) => panic!("{} reads the item {item}: {error}", device.label),
    };
    read["records"].as_array()?.first()?["value"]["title"]
        .as_str()
        .map(str::to_owned)
}

/// The controls `device`'s window lists, each with its identity and rect.
#[track_caller]
fn targets(device: &Device) -> Vec<Value> {
    let answer = device.ask(&json!({"op": "list_targets"}));
    answer["targets"]
        .as_array()
        .unwrap_or_else(|| panic!("{} lists its controls: {answer}", device.label))
        .clone()
}

/// Whether `target` is the control the example declares as `name`.
fn is(target: &Value, name: &str) -> bool {
    target["identity"]
        .as_str()
        .is_some_and(|identity| identity.contains(declared(name)))
}

/// Wait until the app on `device` draws exactly `wanted` as its item's title.
#[track_caller]
fn wait_for_title(device: &Device, workspace: &str, item: &str, wanted: &str) -> String {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let read = title_on(device, workspace, item);
        if read.as_deref() == Some(wanted) {
            return wanted.to_owned();
        }
        assert!(
            Instant::now() < deadline,
            "{}'s checklist never read {wanted:?}; it read {read:?}\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Where `device` draws the window in front: the surface of its active window, on screen.
#[track_caller]
fn front_window(device: &Device) -> [f64; 4] {
    let answer = device.ask(&json!({"op": "windows"}));
    let front = answer["answer"]["windows"]
        .as_array()
        .and_then(|windows| {
            windows
                .iter()
                .find(|window| window["active"] == json!(true))
        })
        .unwrap_or_else(|| panic!("{} has a window in front: {answer}", device.label));
    let geometry = front["surface"]["geometry"]
        .as_array()
        .filter(|geometry| geometry.len() == 4)
        .unwrap_or_else(|| panic!("{}'s window in front is drawn: {front}", device.label));
    [0_usize, 1, 2, 3].map(|at| geometry[at].as_f64().unwrap_or_default())
}

/// Where the item's title stands on `device`'s screen, in the window in front, as the window
/// describes it, once the window draws it: the record can reach the device a frame before its
/// window shows it, and a person looks until they see it, wheeling the window to it when it
/// stands past the window's edge. Both members' windows of the workspace's checklist stand on
/// each device's desktop: a press in the one behind brings it to the front, and puts no caret
/// anywhere.
#[track_caller]
fn title_rect(device: &Device) -> [f64; 4] {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let shown = targets(device);
        let [fx, fy, fw, fh] = front_window(device);
        // The field an item's title is bound to, as the window names the control, where it
        // stands: its middle.
        let titles: Vec<([f64; 4], (f64, f64))> = shown
            .iter()
            .filter(|target| is(target, "Item.title"))
            .filter_map(|target| {
                let rect = target["rect"].as_array().filter(|rect| rect.len() == 4)?;
                let rect = [0_usize, 1, 2, 3].map(|at| rect[at].as_f64());
                let [Some(x), Some(y), Some(width), Some(height)] = rect else {
                    return None;
                };
                Some(([x, y, width, height], (x + width / 2.0, y + height / 2.0)))
            })
            .collect();
        let in_view =
            |(cx, cy): (f64, f64)| (fx..fx + fw).contains(&cx) && (fy..fy + fh).contains(&cy);
        if let Some((title, _)) = titles.iter().find(|(_, middle)| in_view(*middle)) {
            return *title;
        }
        // A title the window lays out past its edge, as in a window sharing its strip with
        // another: a person wheels the window until it stands in view.
        if let Some((_, (_, cy))) = titles.first() {
            let middle = fy + fh / 2.0;
            let answer = device.ask(&json!({
                "op": "scroll",
                "x": fx + fw / 2.0,
                "y": middle,
                "dx": 0.0,
                "dy": middle - cy,
            }));
            assert!(
                answer.get("err").is_none(),
                "{} wheels its window to the item: {answer}\n{}",
                device.label,
                device.diagnostic()
            );
        }
        assert!(
            Instant::now() < deadline,
            "{} shows no item's title in its window in front: {shown:?}\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Put the caret in the item's title on `device`, as a person pressing in it does.
#[track_caller]
fn press_in_the_title(device: &Device) {
    let [x, y, width, height] = title_rect(device);
    let answer = device.ask(&json!({
        "op": "click_at",
        "x": x + width / 2.0,
        "y": y + height / 2.0,
    }));
    assert!(
        answer.get("err").is_none(),
        "{} presses in its title: {answer}\n{}",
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

/// One version of the checklist as its history lists it: who made it (`actor`, `by`), the action
/// it was (`verb`), its change (`change`), and for an undo the changes it took back (`takes_back`).
type Step = Value;

/// Whether the member whose key is `member` (hex) made `step`: the member the change names as its
/// author, or the one its version is listed by.
fn by(step: &Step, member: &str) -> bool {
    ["actor", "by"].iter().any(|key| {
        step.get(*key)
            .is_some_and(|who| who.to_string().contains(member))
    })
}

/// Whether `step` is text typed into a field: the only field this test types in is a title.
fn is_title_edit(step: &Step) -> bool {
    step.get("takes_back").is_none() && step["verb"] == json!("edit-text")
}

/// The checklist's versions as `device`'s history lists them to the person looking at it, oldest
/// first, through the history action every app's record publishes.
#[track_caller]
fn history(device: &Device) -> Vec<Step> {
    let answer = device.app_act(SHARED_CHECKLIST, "history", &json!({"last": 200}));
    let versions = answer
        .pointer("/update/output/value/versions")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("{} lists the checklist's history: {answer}", device.label));
    versions.clone()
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
                "{} takes back its own step: {answer}\n{}",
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

/// Wait until `device` draws the title's region twice the same, and answer that picture: what the
/// title looks like once nothing in it is moving.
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
            "{}'s title never came to rest\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// Wait until the title on `device` is drawn differently from `before`, and answer the picture
/// that shows it.
#[track_caller]
fn wait_for_the_title_to_change(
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
            "{}'s title never drew {what}\n{}",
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
fn an_edit_on_one_members_checklist_reaches_the_other_with_its_caret_and_history() {
    let (site, ada, bob, first, second) =
        two_people_at_a_site_carrying(&[], super::common::people::Device::install_shared_checklist);
    show(&first, &site);
    show(&second, &site);
    // Both devices read the workspace they joined as their person: a refused read is why the
    // checklist its app draws never fills in, and nothing can be typed into either window.
    for device in [&first, &second] {
        device.wait_reading(&site.workspace);
    }
    first.open_with(&second, SHARED_CHECKLIST);

    // The first member adds an item, through the action its Add button invokes.
    let added = first.app_act(SHARED_CHECKLIST, "add", &json!({"title": ADDED}));
    assert!(
        added.get("err").is_none(),
        "{} adds {ADDED:?}: {added}\n{}",
        first.label,
        first.diagnostic()
    );
    // The item is a record of the workspace's, which the add answers with.
    let item = added
        .pointer("/update/output/value/id")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{} adds an item and names it: {added}", first.label))
        .to_owned();
    wait_for_title(&first, &site.workspace, &item, ADDED);

    // The other's open checklist shows the same item: the record reached its device, and its app
    // merged the change into its own document.
    assert_eq!(
        wait_for_title(&second, &site.workspace, &item, ADDED),
        ADDED
    );

    // Typed into the item's title on the first device, through its own window.
    press_in_the_title(&first);
    press_key(&first, "End");
    first.type_text(TYPED);
    let titled = format!("{ADDED}{TYPED}");
    wait_for_title(&first, &site.workspace, &item, &titled);

    // The other's open checklist shows the same words: a field edit is collaborative text, not a
    // value that replaces the other's.
    assert_eq!(
        wait_for_title(&second, &site.workspace, &item, &titled),
        titled
    );

    // The first member's caret arrives on the second device: it is drawn in the title at rest,
    // moves when they move it, and moves again, while the words stay the ones already read.
    let home = crate::common::private_home();
    let title_on_second = title_rect(&second);
    let rest = rest_within(&second, home.path(), title_on_second);
    press_key(&first, "Home");
    let at_start = wait_for_the_title_to_change(
        &second,
        home.path(),
        &rest,
        title_on_second,
        "the first's caret",
    );
    press_key(&first, "End");
    let at_end = wait_for_the_title_to_change(
        &second,
        home.path(),
        &at_start,
        title_on_second,
        "the caret move along it",
    );
    assert_ne!(
        changed_in(&at_start, &at_end, title_on_second),
        0,
        "the caret moved with the first member, so it is theirs and it is here"
    );
    assert_eq!(
        title_on(&second, &site.workspace, &item).as_deref(),
        Some(titled.as_str()),
        "the caret moved and no word did\n{}",
        second.diagnostic()
    );

    // And the other way: the second member's caret arrives on the first device and moves with
    // them. Only the title's start is read there, where the second member's caret goes: the
    // first member's own caret stands at its end.
    let start_on_first = {
        let [x, y, width, height] = title_rect(&first);
        [x, y, width * 0.4, height]
    };
    let rest = rest_within(&first, home.path(), start_on_first);
    press_in_the_title(&second);
    press_key(&second, "Home");
    let at_start = wait_for_the_title_to_change(
        &first,
        home.path(),
        &rest,
        start_on_first,
        "the second's caret",
    );
    for _ in 0..3 {
        press_key(&second, "ArrowRight");
    }
    let along = wait_for_the_title_to_change(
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
        title_on(&first, &site.workspace, &item).as_deref(),
        Some(titled.as_str()),
        "the caret moved and no word did\n{}",
        first.diagnostic()
    );

    // Both members type in the one title at once, each at their own caret: the first at its end,
    // the second at its start, neither waiting for the other's words. The two runs of characters
    // meet in the middle instead of one overwriting the other.
    press_in_the_title(&second);
    press_key(&second, "Home");
    press_key(&first, "End");
    first.type_text(AT_END);
    second.type_text(AT_START);
    let merged = format!("{AT_START}{titled}{AT_END}");
    assert_eq!(
        wait_for_title(&second, &site.workspace, &item, &merged),
        merged
    );
    assert_eq!(
        wait_for_title(&first, &site.workspace, &item, &merged),
        merged
    );

    // One undo takes back the first member's own step, and only that: both devices read the
    // second member's word still there.
    undo(&first);
    let ada_hex = hex::encode(ada.public);
    let bob_hex = hex::encode(bob.public);
    let after = format!("{AT_START}{titled}");
    assert_eq!(
        wait_for_title(&first, &site.workspace, &item, &after),
        after
    );
    assert_eq!(
        wait_for_title(&second, &site.workspace, &item, &after),
        after
    );

    // The second device's history names each change by the member who made it: the first
    // member's added item and title edits, the second member's concurrent edit, and the first
    // member's undo taking back only their own step.
    let steps = history(&second);
    assert!(
        steps
            .iter()
            .any(|step| by(step, &ada_hex) && step["verb"] == json!(declared("add@Checklist"))),
        "the second device reads the first's added item as theirs: {steps:#?}"
    );
    assert!(
        steps
            .iter()
            .any(|step| by(step, &ada_hex) && is_title_edit(step)),
        "the second device reads the first's title edits as theirs: {steps:#?}"
    );
    assert!(
        steps
            .iter()
            .any(|step| by(step, &bob_hex) && is_title_edit(step)),
        "the second device reads its own title edit as its member's: {steps:#?}"
    );
    for step in steps.iter().filter(|step| is_title_edit(step)) {
        assert!(
            by(step, &ada_hex) || by(step, &bob_hex),
            "every title edit names one of the two members: {step:#?}"
        );
    }
    let undo_step = steps
        .iter()
        .find(|step| step.get("takes_back").is_some() && by(step, &ada_hex))
        .unwrap_or_else(|| {
            panic!("the second device reads the first's undo as theirs: {steps:#?}")
        });
    let undone: Vec<&str> = undo_step["takes_back"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let taken_back = steps
        .iter()
        .filter(|step| {
            step["change"]
                .as_str()
                .is_some_and(|change| undone.contains(&change))
        })
        .collect::<Vec<_>>();
    assert!(
        !undone.is_empty() && taken_back.len() == undone.len(),
        "the undo names the steps it took back, each listed: {undo_step:#?}\n{steps:#?}"
    );
    for step in taken_back {
        assert!(
            by(step, &ada_hex),
            "the undo took back only the first member's step: {step:#?}"
        );
        assert!(
            is_title_edit(step),
            "the step it took back is a title edit: {step:#?}"
        );
    }
    assert!(
        !steps
            .iter()
            .any(|step| step.get("takes_back").is_some() && by(step, &bob_hex)),
        "the second member took nothing back: {steps:#?}"
    );
}
