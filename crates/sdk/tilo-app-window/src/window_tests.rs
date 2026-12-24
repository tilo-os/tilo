//! The window's tests: what a person and an app see of one window.

use super::*;
use crate::adapter::{PART, kind};
use tilo_render_protocol::patch::local;

/// `base` edited to `ours` and, meanwhile, to `theirs`: what the text holds once ours is rebased
/// over theirs.
fn merged(base: &str, ours: &str, theirs: &str) -> String {
    let (at, delete, insert) =
        rebase_splice(splice_between(base, ours), splice_between(base, theirs));
    let mut text = theirs.to_owned();
    text.replace_range(at..at.saturating_add(delete), &insert);
    text
}

#[test]
fn held_typing_is_rebased_over_what_the_app_changed_since_it_was_typed() {
    // Typed at the end while the app changed nothing: as typed.
    assert_eq!(
        merged("Q3 summari", "Q3 summarise", "Q3 summari"),
        "Q3 summarise"
    );
    // The app inserted before the typing: the typing keeps its place in the text.
    assert_eq!(merged("plan", "plans", "Q3 plan"), "Q3 plans");
    // The app inserted after it: untouched.
    assert_eq!(merged("plan", "Xplan", "plan v2"), "Xplan v2");
    // Both inserted at one place: theirs first, ours after.
    assert_eq!(merged("", "abc", "note"), "noteabc");
    // The entry emptied itself after a submit the app took and emptied too: nothing left to do.
    assert_eq!(merged("New task", "", ""), "");
    // The person deleted a word and its space, the app replaced the word: the app's word stands,
    // the space the person deleted goes.
    assert_eq!(
        merged("alpha beta gamma", "alpha gamma", "alpha B gamma"),
        "alpha Bgamma"
    );
    // The person deleted across what the app inserted into: the rest of their delete goes.
    assert_eq!(merged("abcdef", "af", "abXcdef"), "aXf");
    // Multi-byte text keeps whole characters.
    assert_eq!(merged("日本", "日本語", "新日本"), "新日本語");
}

#[test]
fn a_splice_is_where_the_texts_differ() {
    assert_eq!(
        splice_between("Q3 plan", "Q3 plans"),
        (7, 0, "s".to_owned())
    );
    assert_eq!(splice_between("Q3 plans", "Q3"), (2, 6, String::new()));
    assert_eq!(splice_between("abc", "aXc"), (1, 1, "X".to_owned()));
    assert_eq!(splice_between("", "hi"), (0, 0, "hi".to_owned()));
    assert_eq!(splice_between("aa", "aaa"), (2, 0, "a".to_owned()));
    assert_eq!(splice_between("né", "nè"), (1, 2, "è".to_owned()));
    for (before, after) in [("naïve", "naive"), ("日本", "日本語"), ("x", "")] {
        let (at, delete, insert) = splice_between(before, after);
        let mut text = before.to_owned();
        text.replace_range(at..at.saturating_add(delete), &insert);
        assert_eq!(text, after);
    }
}

fn window() -> (local::End, AppWindow) {
    let (app, end) = local::pair();
    (app, AppWindow::new(Box::new(end), Vec::new()))
}

fn send(app: &mut local::End, batch: &[ToUi]) {
    app.send(wire::encode_batch(batch).expect("encodes"))
        .expect("sends");
}

fn sent(app: &mut local::End) -> Vec<ToApp> {
    received(app)
        .into_iter()
        .map(|message| message.with_taken_at(None))
        .collect()
}

/// What the window sent, as it was sent: when the window took each keystroke is the window's own
/// clock, which [`sent`] leaves out for the tests of what was typed, and which
/// [`a_keystroke_carries_when_the_window_took_it`] reads.
fn received(app: &mut local::End) -> Vec<ToApp> {
    let mut out = Vec::new();
    while let Some(batch) = app.recv().expect("receives") {
        out.extend(wire::decode_batch::<ToApp>(&batch).expect("a batch"));
    }
    out
}

fn fired(app: &mut local::End) -> Vec<ToApp> {
    sent(app)
        .into_iter()
        .filter(|message| matches!(message, ToApp::Fire { .. }))
        .collect()
}

fn doc() -> ResourceRef {
    ResourceRef {
        id: "doc".to_owned(),
        ty: "notes.Note".to_owned(),
    }
}

fn titled_page() -> Vec<ToUi> {
    let mut input = UiNode::empty("ui.TextInput", "title");
    input.binding = Some(crate::Binding {
        field: Some(("doc/notes:a".to_owned(), "title".to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: "Title".to_owned(),
    });
    let mut page = UiNode::empty("stack", "page");
    page.children.push(input);
    vec![
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: page,
            front: None,

            capture_protected: false,
        },
        ToUi::Bound {
            level: Level::Root,
            key: "title".to_owned(),
            value: Value::text("Q3"),
            acked: 0,
        },
    ]
}

fn spaces(app: &mut local::End) -> Vec<(Level, String, f32, f32)> {
    sent(app)
        .into_iter()
        .filter_map(|message| match message {
            ToApp::Space {
                level,
                key,
                width,
                height,
                ..
            } => Some((level, key, width, height)),
            _ => None,
        })
        .collect()
}

/// Every widget under `widget`, itself included, by address.
fn every_widget(widget: &dyn tilo_ui_base::widget::Widget, out: &mut Vec<usize>) {
    out.push(std::ptr::from_ref(widget).cast::<()>() as usize);
    for child in widget.children() {
        every_widget(child, out);
    }
}

/// The same view sent twice builds no part of it again: what a window shows when nothing changed
/// keeps the widgets it drew, a dock's run with its items among them.
#[test]
fn the_same_view_sent_twice_composes_no_part_again() {
    let (mut app, mut window) = window();
    send(&mut app, &dock_page());
    let _ = window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (390, 844));
    let _ = harness.poll_frame();
    let drawn = |harness: &mut ui::headless::Driver| {
        let mut drawn = Vec::new();
        every_widget(window_of(harness).body.as_ref(), &mut drawn);
        drawn
    };
    let before = drawn(&mut harness);
    send(&mut app, &dock_page());
    let _ = window_of(&mut harness).receive();
    let _ = harness.poll_frame();
    let after = drawn(&mut harness);
    let kept: Vec<bool> = after.iter().map(|widget| before.contains(widget)).collect();
    assert!(
        kept.iter().all(|kept| *kept),
        "the same view keeps every widget it drew: {kept:?}"
    );
}

#[test]
fn a_dock_reorder_keeps_the_same_buttons_and_moves_their_layout_boxes() {
    for list in [false, true] {
        let along = |p: ui::kurbo::Point| if list { p.y } else { p.x };
        let page = |reversed: bool| {
            let mut messages = dock_page();
            let run = messages
                .iter_mut()
                .find_map(|message| match message {
                    ToUi::Open { tree, .. } => tree.children.first_mut(),
                    _ => None,
                })
                .expect("dock");
            if list {
                run.props
                    .insert("axis".into(), Value::Enum("vertical".into()));
                run.props
                    .insert("align".into(), Value::Enum("stretch".into()));
            }
            for item in &mut run.children {
                item.props.insert("title".into(), Value::text(&item.key));
                item.children
                    .first_mut()
                    .expect("button")
                    .props
                    .insert("label".into(), Value::text(&item.key));
            }
            if reversed {
                run.children.reverse();
            }
            messages
        };
        let (mut app, mut window) = window();
        send(&mut app, &page(false));
        window.receive();
        let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (390, 210));
        let button = |driver: &mut ui::headless::Driver, key| {
            let view = tilo_ui_base::widget::find_test_id(window_of(driver).body.as_ref(), key)
                .expect("button");
            (
                std::ptr::from_ref(view).cast::<()>() as usize,
                view.get_rect().center(),
            )
        };
        let a = button(&mut harness, "a-button");
        let b = button(&mut harness, "b-button");
        assert!(along(a.1) < along(b.1));
        send(&mut app, &page(true));
        window_of(&mut harness).receive();
        let _ = harness.poll_frame();
        let after_a = button(&mut harness, "a-button");
        let after_b = button(&mut harness, "b-button");
        assert_eq!((after_a.0, after_b.0), (a.0, b.0));
        assert!(along(after_b.1) < along(after_a.1));
    }
}

/// A page with a dock's run, its items and a layers node: what the shell draws under its bar.
fn dock_page() -> Vec<ToUi> {
    let item = |key: &str| {
        let mut item = UiNode::empty("ui.DragItem", key);
        item.children
            .push(UiNode::empty("ui.Button", &format!("{key}-button")));
        item
    };
    let mut run = UiNode::empty("ui.DragRun", "run");
    run.children.push(item("a"));
    run.children.push(item("b"));
    let mut layers = UiNode::empty("layers", "layers");
    layers.children.push(run);
    layers.children.push(UiNode::empty("stack", "above"));
    vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: layers,
        front: None,
        capture_protected: false,
    }]
}

#[test]
fn a_view_is_told_the_space_layout_gave_it_when_it_changes_by_more_than_a_step() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (390, 844));
    let flush = |harness: &mut ui::headless::Driver| {
        harness
            .root_widget_mut()
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<AppWindow>())
            .expect("the window")
            .flush();
    };
    flush(&mut harness);
    let rem = f64::from(ui::widget::arrange::rem_of(harness.theme()));
    let told = spaces(&mut app);
    let [(Level::Root, _, width, height)] = told[..] else {
        panic!("the root view is told its space once: {told:?}");
    };
    assert!(
        (f64::from(width) * rem - 390.0).abs() < 1.0 && f64::from(height) * rem <= 844.0,
        "the window's width, in rem: {width} × {height} at {rem} px"
    );
    // A pixel more moves nothing a view could read: nothing is said.
    harness.resize((391, 844)).expect("lays out");
    flush(&mut harness);
    assert_eq!(spaces(&mut app), []);
    // A desktop window is a new space.
    harness.resize((1280, 800)).expect("lays out");
    flush(&mut harness);
    let told = spaces(&mut app);
    assert!(
        matches!(told[..], [(Level::Root, _, width, _)] if (f64::from(width) * rem - 1280.0).abs() < 1.0),
        "{told:?}"
    );
}

/// A call of another view, placed by layout: the `fragment` a view call stands at, filled with the
/// view's body.
fn view_call(key: &str, fill: i64) -> UiNode {
    let mut call = UiNode::empty("fragment", key);
    call.props.insert("fill".to_owned(), Value::Int(fill));
    call.children = vec![UiNode::empty("stack", &format!("{key}~body"))];
    call
}

/// The window under `harness`.
fn window_of(harness: &mut ui::headless::Driver) -> &mut AppWindow {
    harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<AppWindow>())
        .expect("the window")
}

/// A bar holding the people part, a view call packed by what it holds: the faces where it reads
/// room for them, a count where it reads too little.
fn people_bar(compact: bool) -> Vec<ToUi> {
    let mut faces = UiNode::empty("ui.Text", "people~faces");
    faces.props.insert(
        "value".to_owned(),
        Value::text(if compact { "3" } else { "Ada, Grace and Linus" }),
    );
    let mut body = UiNode::empty("row", "people~body");
    body.children = vec![faces];
    let mut people = UiNode::empty("fragment", "people");
    people.children = vec![body];
    let mut bar = UiNode::empty("row", "bar");
    bar.children = vec![people];
    vec![
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: bar,
            front: None,
            capture_protected: false,
        },
        ToUi::Spaces {
            level: Level::Root,
            keys: vec!["people".to_owned()],
        },
    ]
}

/// A few frames of the people part following what the window tells it, as a view that reads
/// `space` is run again for each room it reads: whether it ends folded, with the last room it was
/// told and the room the window's root was told, in rem.
fn follow_people(
    harness: &mut ui::headless::Driver,
    app: &mut local::End,
    compact: &mut bool,
) -> (f32, f32) {
    const COMPACT_BELOW: f32 = 30.0;
    let (mut people, mut root) = (0.0, 0.0);
    for _ in 0..4 {
        window_of(harness).flush();
        for (_, key, width, _) in spaces(app) {
            if key.is_empty() {
                root = width;
            } else if key == "people" {
                people = width;
                let folds = width < COMPACT_BELOW;
                if folds != *compact {
                    *compact = folds;
                    send(app, &people_bar(folds));
                    window_of(harness).receive();
                }
            }
        }
        harness.relayout();
    }
    (people, root)
}

/// A view call packed by what it holds is told the room layout offers it, never the size of what
/// it drew: the people part of a bar draws its faces where it reads room for them, and reading
/// only the faces' own width would fold it, and keep it folded in a bar with room to spare.
#[test]
fn a_call_packed_by_its_content_is_told_the_room_it_is_offered_not_what_it_drew() {
    let (mut app, mut window) = window();
    send(&mut app, &people_bar(false));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1200, 600));
    let rem = ui::widget::arrange::rem_of(harness.theme());
    let mut compact = false;
    let (people, root) = follow_people(&mut harness, &mut app, &mut compact);
    let drawn = widget_rects(window_of(&mut harness).body.as_ref())
        .get("people~faces")
        .map(|rect| rect.width() as f32 / rem)
        .expect("the faces are drawn");
    assert!(
        drawn < 30.0,
        "the faces take far less than the bar: {drawn} rem"
    );
    assert!(
        !compact && (people - root).abs() < 4.0,
        "the part reads the bar's room, {root} rem, not the {drawn} rem it drew: {people} rem"
    );
    // A narrow bar offers less room: the part folds, and stays folded.
    harness.resize((400, 600)).expect("lays out");
    let (people, root) = follow_people(&mut harness, &mut app, &mut compact);
    assert!(compact, "a {root} rem bar folds the part: {people} rem");
    // Wide again, it unfolds: what it drew while folded never held it there.
    harness.resize((1200, 600)).expect("lays out");
    let (people, root) = follow_people(&mut harness, &mut app, &mut compact);
    assert!(!compact, "a {root} rem bar unfolds the part: {people} rem");
}

/// A view that moves a call it reads the room of into a new container, beside another, changes its
/// tree in place: the call's old node leaves the tree and a new one stands in it, under the same
/// body. The room the call is told is read from the node it stands at now, never the one it left.
#[test]
fn a_call_moved_in_place_is_told_the_room_of_where_it_stands_now() {
    let (mut app, mut window) = window();
    send(&mut app, &people_bar(false));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1200, 600));
    let mut compact = false;
    follow_people(&mut harness, &mut app, &mut compact);
    let mut moved = people_bar(false);
    let ToUi::Open { tree: bar, .. } = &mut moved[0] else {
        panic!("people_bar opens the bar first");
    };
    let mut wrap = UiNode::empty("stack", "wrap");
    wrap.props.insert("fill".to_owned(), Value::Int(1));
    wrap.children = std::mem::take(&mut bar.children);
    bar.children = vec![wrap, view_call("beside", 1)];
    send(&mut app, &moved);
    window_of(&mut harness).receive();
    harness.relayout();
    window_of(&mut harness).flush();
    harness.relayout();
    window_of(&mut harness).flush();
    let rem = ui::widget::arrange::rem_of(harness.theme());
    let told = spaces(&mut app);
    assert!(
        told.iter().any(|(_, key, width, _)| key == "people"
            && (f64::from(*width * rem) - 600.0).abs() < 4.0 * f64::from(rem)),
        "the moved call reads the half of the bar its new container offers it: {told:?}"
    );
}

#[test]
fn a_view_call_that_reads_its_space_is_told_the_size_layout_gave_it() {
    let (mut app, mut window) = window();
    let mut bar = UiNode::empty("row", "bar");
    bar.children = vec![view_call("left", 1), view_call("right", 1)];
    send(
        &mut app,
        &[
            ToUi::Open {
                level: Level::Root,
                target: doc(),
                tree: bar,
                front: None,
                capture_protected: false,
            },
            // The app says which of its view calls read the space they are given.
            ToUi::Spaces {
                level: Level::Root,
                keys: vec!["left".to_owned(), "right".to_owned()],
            },
        ],
    );
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (800, 600));
    let flush = |harness: &mut ui::headless::Driver| {
        harness
            .root_widget_mut()
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<AppWindow>())
            .expect("the window")
            .flush();
    };
    flush(&mut harness);
    let rem = f64::from(ui::widget::arrange::rem_of(harness.theme()));
    let told = spaces(&mut app);
    let row = told
        .iter()
        .find(|(_, key, _, _)| key.is_empty())
        .map(|(_, _, width, _)| f64::from(*width) * rem)
        .expect("the level's root is told its space");
    // Each half of the row, as layout placed it, beside the level's own root.
    for key in ["left", "right"] {
        let found = told
            .iter()
            .find(|(_, told, _, _)| told == key)
            .unwrap_or_else(|| panic!("{key} is told its space: {told:?}"));
        assert!(
            (f64::from(found.2) * rem - row / 2.0).abs() < 8.0,
            "{key} has half the row of {row} px: {found:?} at {rem} px"
        );
    }
    // A wider window is a new size for each of them, and for the root.
    harness.resize((1000, 600)).expect("lays out");
    flush(&mut harness);
    let told = spaces(&mut app);
    let row = told
        .iter()
        .find(|(_, key, _, _)| key.is_empty())
        .map(|(_, _, width, _)| f64::from(*width) * rem)
        .expect("the level's root follows the resize");
    let left = told
        .iter()
        .find(|(_, told, _, _)| told == "left")
        .unwrap_or_else(|| panic!("left follows the resize: {told:?}"));
    assert!(
        (f64::from(left.2) * rem - row / 2.0).abs() < 8.0,
        "left has half the wider row of {row} px: {left:?} at {rem} px"
    );
    // A call the app says reads no space is not measured: nothing more is said of it.
    send(
        &mut app,
        &[ToUi::Spaces {
            level: Level::Root,
            keys: vec!["left".to_owned()],
        }],
    );
    harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<AppWindow>())
        .expect("the window")
        .receive();
    harness.resize((900, 600)).expect("lays out");
    flush(&mut harness);
    let told = spaces(&mut app);
    assert!(
        told.iter().any(|(_, key, _, _)| key == "left"),
        "left follows: {told:?}"
    );
    assert!(
        !told.iter().any(|(_, key, _, _)| key == "right"),
        "right reads no space now: {told:?}"
    );
}

/// What the person types goes to the app with when the window took their keystroke: a run of
/// typing is one step of theirs, and an app busy writing each letter must not read its own delay
/// as a pause between them.
#[test]
fn a_keystroke_carries_when_the_window_took_it() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    let before = tilo_process_services::time::unix_now_ms();
    window.act(UiEvent::Edit("title".to_owned(), "Q3 plan".to_owned()));
    window.flush();
    let after = tilo_process_services::time::unix_now_ms();
    assert!(
        matches!(
            &received(&mut app)[..],
            [ToApp::Splice {
                taken_at: Some(at),
                ..
            }] if (before..=after).contains(at)
        ),
        "the splice says when the window took the key"
    );
}

#[test]
fn typing_is_sent_as_splices_and_what_the_app_sent_before_it_saw_them_is_not_shown() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    assert_eq!(window.bound_value("title"), Some(Value::text("Q3")));
    // The person types: the field shows it at once (it is the toolkit's), and the app hears of it
    // as a splice of what the field showed.
    window.act(UiEvent::Edit("title".to_owned(), "Q3 plan".to_owned()));
    window.flush();
    assert_eq!(
        sent(&mut app),
        [ToApp::Splice {
            level: Level::Root,
            target: doc(),
            key: "title".to_owned(),
            seq: 1,
            at: 2,
            delete: 0,
            insert: " plan".to_owned(),
            shown: "Q3".to_owned(),
            taken_at: None,
        }]
    );
    // What the app sent before it took the splice does not take the typing back.
    send(
        &mut app,
        &[ToUi::Bound {
            level: Level::Root,
            key: "title".to_owned(),
            value: Value::text("Q3"),
            acked: 0,
        }],
    );
    window.receive();
    assert_eq!(
        window.bound_value("title"),
        Some(Value::text("Q3 plan")),
        "the field keeps what the person typed"
    );
    window.act(UiEvent::Edit("title".to_owned(), "Q3 plans".to_owned()));
    window.flush();
    assert!(
        matches!(&sent(&mut app)[..], [ToApp::Splice { seq: 2, at: 7, delete: 0, insert, .. }] if insert == "s"),
        "the next splice is against what the person typed"
    );
    // What it sent once it took them is shown.
    send(
        &mut app,
        &[ToUi::Bound {
            level: Level::Root,
            key: "title".to_owned(),
            value: Value::text("Q3 plans"),
            acked: 2,
        }],
    );
    window.receive();
    assert_eq!(window.bound_value("title"), Some(Value::text("Q3 plans")));
}

#[test]
fn saved_waits_for_the_edit_the_window_is_showing() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    send(&mut app, &[ToUi::Save(wire::SaveStatus::Saved)]);
    window.receive();
    let reply = |title: &str, acked| ToUi::Bound {
        level: Level::Root,
        key: "title".to_owned(),
        value: Value::text(title),
        acked,
    };
    for title in ["Q3 plan", "Q3 plans"] {
        window.act(UiEvent::Edit("title".to_owned(), title.to_owned()));
        window.flush();
    }
    assert_eq!(window.save.state(), Some(&ui::SaveState::Saving));
    // The store saved the first edit while the second was on its way.
    send(
        &mut app,
        &[reply("Q3 plan", 1), ToUi::Save(wire::SaveStatus::Saved)],
    );
    window.receive();
    assert_eq!(window.save.state(), Some(&ui::SaveState::Saving));
    send(&mut app, &[reply("Q3 plans", 2)]);
    window.receive();
    assert_eq!(window.save.state(), Some(&ui::SaveState::Saved));
}

/// A rich text's value is counted as a splice is: a value the app sent before it took the words
/// the person typed after it does not become the base their next words are placed against, or
/// the app would hold the tail of the burst twice.
#[test]
fn a_refused_native_rich_edit_keeps_the_visible_draft_without_resending() {
    let mut draft = wire::rich::RichText::default();
    draft.blocks.push(wire::rich::Block {
        kind: "paragraph".into(),
        text: "Lake!".into(),
        ..Default::default()
    });
    let empty = wire::rich::RichText::default();
    let (mut app, mut window) = window();
    send(
        &mut app,
        &bound_page("ui.RichInput", &[], Value::Rich(empty.clone())),
    );
    window.receive();
    window.act(UiEvent::EditRich(
        "field".into(),
        wire::rich::RichEdits {
            base: empty.clone(),
            now: draft.clone(),
            record: false,
            accepted: false,
        },
        None,
    ));
    window.flush();
    assert_eq!(sent(&mut app).len(), 1);
    send(
        &mut app,
        &[
            ToUi::Bound {
                level: Level::Root,
                key: "field".into(),
                value: Value::Rich(empty),
                acked: 0,
            },
            ToUi::Save(wire::SaveStatus::Failed(
                "This workspace cannot safely save this edit.".into(),
            )),
        ],
    );
    window.receive();
    window.flush();
    assert_eq!(window.bound_value("field"), Some(Value::Rich(draft)));
    assert!(sent(&mut app).is_empty());
}

#[test]
fn a_value_the_app_sent_before_it_took_a_rich_edit_is_not_the_base_of_the_next() {
    let words = |text: &str| wire::rich::RichText {
        blocks: vec![wire::rich::Block {
            kind: "paragraph".to_owned(),
            text: text.to_owned(),
            ..wire::rich::Block::default()
        }],
        ..wire::rich::RichText::default()
    };
    let rich = |text: &str| Value::Rich(words(text));
    let edit = |now: &str| {
        UiEvent::EditRich(
            "field".to_owned(),
            wire::rich::RichEdits {
                base: wire::rich::RichText::default(),
                now: words(now),
                record: false,
                accepted: false,
            },
            None,
        )
    };
    let reply = |text, acked| ToUi::Bound {
        level: Level::Root,
        key: "field".to_owned(),
        value: rich(text),
        acked,
    };
    let (mut app, mut window) = window();
    let empty = Value::Rich(wire::rich::RichText::default());
    send(&mut app, &bound_page("ui.RichInput", &[], empty));
    window.receive();
    // The person types a burst, each letter a whole value.
    for typed in ["H", "Hello the", "Hello there"] {
        window.act(edit(typed));
    }
    window.flush();
    assert_eq!(sent(&mut app).len(), 3, "each letter goes as it is typed");
    // The app's answer is the value it held when it took the first letter: the two after it
    // are still on their way.
    send(&mut app, &[reply("H", 1)]);
    window.receive();
    assert_eq!(
        window.bound_value("field"),
        Some(rich("Hello there")),
        "the app's value from before the burst took them does not take the field's words"
    );
    window.act(edit("Hello there!"));
    // The control reported its final character, but the window has not flushed
    // this turn yet. The reply acknowledges every character except that one.
    send(&mut app, &[reply("Hello there", 3)]);
    window.receive();
    assert_eq!(window.bound_value("field"), Some(rich("Hello there!")));
    window.flush();
    // The letter goes on from what the window last sent, so it goes as the one letter it adds.
    let placed: Vec<_> = sent(&mut app)
        .into_iter()
        .filter_map(|message| match message {
            ToApp::SpliceRich {
                block,
                at,
                delete,
                insert,
                ..
            } => Some((block, at, delete, insert)),
            _ => None,
        })
        .collect();
    assert_eq!(
        placed.last(),
        Some(&(0, 11, 0, "!".to_owned())),
        "the next letter is placed against what the person typed, not the value the app held"
    );

    // A full resend carries the app's edit count along with the field.
    let mut reopened = bound_page("ui.RichInput", &[], rich("Hello there!"));
    let ToUi::Bound { acked, .. } = &mut reopened[1] else {
        panic!("expected the field with the view");
    };
    *acked = 4;
    send(&mut app, &reopened);
    window.receive();
    window.act(edit("Hello there!!"));
    window.flush();
    send(&mut app, &reopened[1..]);
    window.receive();
    assert_eq!(window.bound_value("field"), Some(rich("Hello there!!")));

    // Once the key lands, a new value from another editor is visible.
    send(&mut app, &[reply("Hello there!! Welcome.", 5)]);
    window.receive();
    assert_eq!(
        window.bound_value("field"),
        Some(rich("Hello there!! Welcome."))
    );
}

/// Typing in a rich-text field goes to the app as the words each key spliced into its
/// paragraph, once the app holds what the field's last gesture made: a key costs what it changed,
/// never the paragraph it changed. A gesture that changes more than one paragraph's words goes
/// whole.
#[test]
fn a_rich_fields_typing_goes_as_the_words_each_key_spliced() {
    let paragraphs = |texts: &[&str]| wire::rich::RichText {
        blocks: texts
            .iter()
            .map(|text| wire::rich::Block {
                kind: "paragraph".to_owned(),
                text: (*text).to_owned(),
                ..wire::rich::Block::default()
            })
            .collect(),
        ..wire::rich::RichText::default()
    };
    let edit = |base: &[&str], now: &[&str]| {
        UiEvent::EditRich(
            "field".to_owned(),
            wire::rich::RichEdits {
                base: paragraphs(base),
                now: paragraphs(now),
                record: false,
                accepted: false,
            },
            None,
        )
    };
    let (mut app, mut window) = window();
    send(
        &mut app,
        &bound_page(
            "ui.RichInput",
            &[],
            Value::Rich(paragraphs(&["a long note"])),
        ),
    );
    window.receive();
    window.act(edit(&["a long note"], &["a long note."]));
    window.act(edit(&["a long note."], &["a long note. "]));
    window.act(edit(&["a long note. "], &["a long note. ", "Then"]));
    window.act(edit(
        &["a long note. ", "Then"],
        &["a long note. ", "Then!"],
    ));
    window.flush();
    let went: Vec<String> = sent(&mut app)
        .into_iter()
        .filter_map(|message| match message {
            ToApp::EditRich { edits, .. } => Some(format!("whole {:?}", edits.now.blocks.len())),
            ToApp::SpliceRich {
                block, at, insert, ..
            } => Some(format!("{insert:?} at {block}:{at}")),
            _ => None,
        })
        .collect();
    assert_eq!(
        went,
        [
            "whole 1".to_owned(),
            "\" \" at 0:12".to_owned(),
            "whole 2".to_owned(),
            "\"!\" at 1:4".to_owned(),
        ],
        "the first gesture goes whole, as the app holds nothing the window sent; a new paragraph \
         goes whole; every other key as its words"
    );
}

/// A press reaches the app after its compositor's serial, said once while it stays the same.
#[test]
fn a_press_tells_the_app_its_serial_before_it_once() {
    let (mut app, mut harness) = drawn(&keyed_menu("Ctrl+Enter"));
    sent(&mut app);
    tilo_ui_base::press::note(7);
    press(&mut harness, &["command"], "Enter");
    answer_presses(&mut app, &mut harness);
    press(&mut harness, &["command"], "Enter");
    let told: Vec<_> = sent(&mut app)
        .into_iter()
        .filter(|told| matches!(told, ToApp::Pressed(_) | ToApp::Fire { .. }))
        .collect();
    let [
        ToApp::Pressed(Some(7)),
        ToApp::Fire { .. },
        ToApp::Fire { .. },
    ] = &told[..]
    else {
        panic!("{told:?}");
    };
    tilo_ui_base::press::forget();
}

/// A press that runs a published action by its key tells the app its serial before the action,
/// and the action's call names it: the person's own press, as the compositor issued it.
#[test]
fn an_action_a_press_runs_names_its_serial() {
    let mut page = plain_page();
    page.push(ToUi::Actions(catalogue_on(
        "doc",
        "Archive",
        Some("Ctrl+e"),
    )));
    let (mut app, mut harness) = drawn(&page);
    sent(&mut app);
    tilo_ui_base::press::note(9);
    press(&mut harness, &["command"], "E");
    let told: Vec<_> = sent(&mut app)
        .into_iter()
        .filter(|told| matches!(told, ToApp::Pressed(_) | ToApp::Invoke { .. }))
        .collect();
    let [
        ToApp::Pressed(Some(9)),
        ToApp::Invoke {
            by: wire::InvokedBy::Pressed(9),
            ..
        },
    ] = &told[..]
    else {
        panic!("{told:?}");
    };
    tilo_ui_base::press::forget();
}

#[test]
fn typing_after_a_press_goes_to_the_field_as_the_press_left_it_once_the_app_ran_it() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    // A press, and typing at once into the field focused: the typing waits for the press.
    window.act(UiEvent::Press("new".to_owned()));
    window.act(UiEvent::Edit("title".to_owned(), "Q3 x".to_owned()));
    window.flush();
    assert!(
        matches!(&sent(&mut app)[..], [ToApp::Fire { key, .. }] if key == "new"),
        "the press goes at once, the typing waits"
    );
    window.act(UiEvent::Edit("title".to_owned(), "Q3 xy".to_owned()));
    window.flush();
    assert!(sent(&mut app).is_empty(), "still waiting for the press");
    // The press opened another note into the field, and the app says it ran it: what was typed goes
    // to that note's title, at its end.
    let mut opened = titled_page();
    opened[1] = ToUi::Bound {
        level: Level::Root,
        key: "title".to_owned(),
        value: Value::text("Untitled"),
        acked: 0,
    };
    opened.push(ToUi::Took { fired: 1 });
    send(&mut app, &opened);
    window.receive();
    window.flush();
    assert_eq!(
        sent(&mut app),
        [ToApp::Splice {
            level: Level::Root,
            target: doc(),
            key: "title".to_owned(),
            seq: 1,
            at: 8,
            delete: 0,
            insert: " xy".to_owned(),
            shown: "Untitled".to_owned(),
            taken_at: None,
        }]
    );
    assert_eq!(
        window.bound_value("title"),
        Some(Value::text("Untitled xy"))
    );
    // From here on typing goes as it is typed.
    window.act(UiEvent::Edit("title".to_owned(), "Untitled xyz".to_owned()));
    window.flush();
    assert!(
        matches!(&sent(&mut app)[..], [ToApp::Splice { seq: 2, at: 11, insert, .. }] if insert == "z")
    );
}

/// Typing that went out as splices, then a press, then more typing held for it: the app answers
/// the press with what the field held before it took the splices (sent before it saw them), and
/// the held typing still lands after what was typed before it. "summari" sent, then "se" held,
/// is "summarise" in the app, never "summaries" from the held letters placed against the text the
/// app no longer holds.
#[test]
fn typing_held_for_a_press_lands_after_what_was_typed_before_it_whatever_the_app_sent_before_it_took_that()
 {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    window.act(UiEvent::Edit("title".to_owned(), "Q3 summari".to_owned()));
    window.flush();
    assert!(
        matches!(&sent(&mut app)[..], [ToApp::Splice { seq: 1, at: 2, delete: 0, insert, .. }] if insert == " summari"),
        "the typing goes as it is typed"
    );
    // A press, and typing at once: the typing waits for the press.
    window.act(UiEvent::Press("new".to_owned()));
    window.act(UiEvent::Edit("title".to_owned(), "Q3 summaris".to_owned()));
    window.act(UiEvent::Edit("title".to_owned(), "Q3 summarise".to_owned()));
    window.flush();
    assert!(
        matches!(&sent(&mut app)[..], [ToApp::Fire { key, .. }] if key == "new"),
        "the press goes at once, the typing waits"
    );
    // The app sent the field as it held it before it took the first splice, then ran the press.
    send(
        &mut app,
        &[
            ToUi::Bound {
                level: Level::Root,
                key: "title".to_owned(),
                value: Value::text("Q3"),
                acked: 0,
            },
            ToUi::Took { fired: 1 },
        ],
    );
    window.receive();
    window.flush();
    // The app holds "Q3 summari": what was held goes after it.
    let mut app_text = "Q3 summari".to_owned();
    for message in sent(&mut app) {
        if let ToApp::Splice {
            at, delete, insert, ..
        } = message
        {
            let at = at as usize;
            app_text.replace_range(at..at + delete as usize, &insert);
        }
    }
    assert_eq!(
        app_text, "Q3 summarise",
        "the letters land in the order typed"
    );
    assert_eq!(
        window.bound_value("title"),
        Some(Value::text("Q3 summarise"))
    );
}

/// A burst of typing and the action that saves it, before a frame carried the typing: every
/// character is sent before the invocation, so the app saves the title the person typed rather
/// than the one it held before the last key.
#[test]
fn a_burst_typed_then_its_action_reaches_the_app_before_the_action_runs() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    sent(&mut app);
    // The person types the title in a burst: each key is a whole value, as the field reports them.
    for typed in ["Q3 p", "Q3 pl", "Q3 pla", "Q3 plan"] {
        window.act(UiEvent::Edit("title".to_owned(), typed.to_owned()));
    }
    // And saves it before a frame carried any of that.
    window.invoke_action(
        tilo_actions::ActionAddress::new("notes:1", "save"),
        None,
        None,
    );
    window.flush();
    let messages = sent(&mut app);
    let invoke = messages
        .iter()
        .position(|message| matches!(message, ToApp::Invoke { .. }))
        .expect("the save is invoked");
    assert!(
        messages[..invoke]
            .iter()
            .any(|m| matches!(m, ToApp::Splice { .. })),
        "the typing goes before the action that reads it: {messages:?}"
    );
    // What the app holds once it took them all is every character typed, in order.
    let mut text = "Q3".to_owned();
    for message in &messages[..invoke] {
        if let ToApp::Splice {
            at, delete, insert, ..
        } = message
        {
            let at = *at as usize;
            text.replace_range(at..at + *delete as usize, insert);
        }
    }
    assert_eq!(text, "Q3 plan", "the save reads the whole burst");
}

/// Typing into a field after a press the app has not run yet, then the press that reads the field:
/// the words go to the app before that press, so its action reads every character typed before it
/// rather than the field as it stood when the earlier press was made.
#[test]
fn typing_held_for_one_press_reaches_the_app_before_the_next_press_runs() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    sent(&mut app);
    // A press the app has not run yet, and the person types into the field: the typing waits for
    // that press, as it may open another note into the field.
    window.act(UiEvent::Press("new".to_owned()));
    window.act(UiEvent::Edit("title".to_owned(), "Q3 plan".to_owned()));
    window.flush();
    assert!(
        matches!(&sent(&mut app)[..], [ToApp::Fire { key, .. }] if key == "new"),
        "the press goes at once, the typing waits"
    );
    // The press that reads the field runs before the app answered the first: the typing goes to
    // the app first, all of it, so the action reads what the person typed.
    window.act(UiEvent::Fire(
        "save".to_owned(),
        "press".to_owned(),
        None,
        None,
    ));
    window.flush();
    let messages = sent(&mut app);
    let fire = messages
        .iter()
        .position(|message| matches!(message, ToApp::Fire { key, .. } if key == "save"))
        .expect("the save fires");
    assert!(
        messages[..fire]
            .iter()
            .any(|message| matches!(message, ToApp::Splice { .. })),
        "the typing goes before the press that reads it: {messages:?}"
    );
    let mut text = "Q3".to_owned();
    for message in &messages[..fire] {
        if let ToApp::Splice {
            at, delete, insert, ..
        } = message
        {
            let at = *at as usize;
            text.replace_range(at..at + *delete as usize, insert);
        }
    }
    assert_eq!(text, "Q3 plan", "the press reads the whole typing");
}

/// Typing into a field the window shows while the app has not answered the window's request for
/// the keyboard to go there, then the press that reads the field: the words go to the app before
/// that press. A person clicks a field and types at once, and the Save they press next reads what
/// the field shows, never what it held before they typed.
#[test]
fn typing_a_shown_field_reaches_the_press_taken_before_the_keyboard_was_answered() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    sent(&mut app);
    // The keyboard is on its way to the field, and the person types into it: the app has the
    // field's value, so the window knows the field and what it shows.
    window.landing = Some("title".to_owned());
    window.hold_for_landing("title", " plan");
    window.act(UiEvent::Fire(
        "save".to_owned(),
        "press".to_owned(),
        None,
        None,
    ));
    window.flush();
    let messages = sent(&mut app);
    let fire = messages
        .iter()
        .position(|message| matches!(message, ToApp::Fire { key, .. } if key == "save"))
        .expect("the save fires");
    assert!(
        messages[..fire].iter().any(|message| matches!(
            message,
            ToApp::Splice { key, insert, .. } if key == "title" && insert == " plan"
        )),
        "the press reads the field the person typed into: {messages:?}"
    );
}

/// Typing meant for a field a press opens, whose value the window has not been sent, still waits
/// for that field: the press that opens it places the words.
#[test]
fn typing_for_a_field_the_window_does_not_show_waits_for_its_press() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    sent(&mut app);
    window.landing = Some("title".to_owned());
    window.hold_for_landing("opened-later", "words");
    window.act(UiEvent::Fire(
        "save".to_owned(),
        "press".to_owned(),
        None,
        None,
    ));
    window.flush();
    assert!(
        !sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Splice { key, .. } if key == "opened-later")),
        "typing for a field no one has shown yet waits for the press that opens it"
    );
}

fn note(id: &str) -> ResourceRef {
    ResourceRef {
        id: id.to_owned(),
        ty: "notes.Note".to_owned(),
    }
}

fn opened_note(id: &str, title: &str) -> Vec<ToUi> {
    let mut input = UiNode::empty("ui.TextInput", "title");
    input.binding = Some(crate::Binding {
        field: Some((format!("{id}/notes:a"), "title".to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: "Title".to_owned(),
    });
    let mut page = UiNode::empty("stack", "note");
    page.children.push(input);
    vec![
        ToUi::Open {
            level: Level::Detail,
            target: note(id),
            tree: page,
            front: Some(wire::Front::Input),

            capture_protected: false,
        },
        ToUi::Bound {
            level: Level::Detail,
            key: "title".to_owned(),
            value: Value::text(title),
            acked: 0,
        },
    ]
}

#[test]
fn typing_into_a_field_put_the_keyboard_in_while_a_press_runs_stays_with_its_note() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    send(&mut app, &opened_note("a", "Alpha"));
    window.receive();
    let title = format!("{DETAIL}title");
    // The person presses New, clicks into note a's title and types there before the app ran the
    // press.
    window.act(UiEvent::Press("new".to_owned()));
    window.flush();
    assert!(
        matches!(&sent(&mut app)[..], [ToApp::Fire { key, .. }] if key == "new"),
        "the press goes at once"
    );
    window.pointed_after = Some(window.fired);
    window.act(UiEvent::Edit(title.clone(), "Alpha!".to_owned()));
    window.flush();
    assert!(sent(&mut app).is_empty(), "the typing waits for the press");
    // The press opened note b, and the app says it ran it.
    let mut opened = opened_note("b", "Untitled");
    opened.push(ToUi::Took { fired: 1 });
    send(&mut app, &opened);
    window.receive();
    window.flush();
    assert_eq!(
        sent(&mut app),
        [ToApp::Splice {
            level: Level::Detail,
            target: note("a"),
            key: "title".to_owned(),
            seq: 0,
            at: 5,
            delete: 0,
            insert: "!".to_owned(),
            shown: "Alpha".to_owned(),
            taken_at: None,
        }],
        "what was typed into note a's title goes to note a"
    );
    assert_eq!(
        window.bound_value(&title),
        Some(Value::text("Untitled")),
        "note b's title shows what it holds, none of note a's typing"
    );
}

#[test]
fn typing_after_a_press_in_the_field_that_still_had_the_keyboard_follows_into_what_it_opens() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    send(&mut app, &opened_note("a", "Alpha"));
    window.receive();
    let title = format!("{DETAIL}title");
    // The person presses New (in the window's bar, which leaves the keyboard in note a's title) and
    // types on at once, before the app ran the press.
    window.act(UiEvent::Press("new".to_owned()));
    window.act(UiEvent::Edit(title.clone(), "AlphaEcho".to_owned()));
    window.flush();
    assert!(
        matches!(&sent(&mut app)[..], [ToApp::Fire { key, .. }] if key == "new"),
        "the typing waits for the press"
    );
    let mut opened = opened_note("b", "Untitled");
    opened.push(ToUi::Took { fired: 1 });
    send(&mut app, &opened);
    window.receive();
    window.flush();
    assert_eq!(
        sent(&mut app),
        [ToApp::Splice {
            level: Level::Detail,
            target: note("b"),
            key: "title".to_owned(),
            seq: 1,
            at: 8,
            delete: 0,
            insert: "Echo".to_owned(),
            shown: "Untitled".to_owned(),
            taken_at: None,
        }],
        "only what was typed after the press goes to note b's title, where the press left \
         the keyboard; note a keeps what it held"
    );
    assert_eq!(
        window.bound_value(&title),
        Some(Value::text("UntitledEcho"))
    );
}

#[test]
fn typing_between_what_a_press_opened_and_its_took_follows_into_the_opened_field() {
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    send(&mut app, &opened_note("a", "Alpha"));
    window.receive();
    let title = format!("{DETAIL}title");
    window.act(UiEvent::Press("new".to_owned()));
    window.flush();
    let _ = sent(&mut app);
    // The note the press opened arrives in one batch, the app's Took in the next; the person types
    // in between, in the field that had the keyboard, which shows note b now.
    send(&mut app, &opened_note("b", ""));
    window.receive();
    window.act(UiEvent::Edit(title, "Echo".to_owned()));
    window.flush();
    assert!(sent(&mut app).is_empty(), "the typing waits for the press");
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    window.receive();
    window.flush();
    assert!(
        matches!(&sent(&mut app)[..], [ToApp::Splice { target, insert, .. }] if *target == note("b") && insert == "Echo"),
        "the typing goes to the opened note's field"
    );
}

#[test]
fn a_batch_that_breaks_the_protocol_shows_the_error_state_and_nothing_else() {
    let (mut app, mut window) = window();
    let unknown = vec![ToUi::Open {
        level: Level::Root,
        target: ResourceRef {
            id: "doc".to_owned(),
            ty: "app.Root".to_owned(),
        },
        tree: UiNode::empty("ui.NoSuchComponent", "root"),
        front: None,
        capture_protected: false,
    }];
    app.send(wire::encode_batch(&unknown).expect("encodes"))
        .expect("sends");
    assert!(window.receive());
    assert!(window.failed().is_some());
    assert!(window.composed().is_none(), "nothing of it was built");
    app.send(b"scribbles".to_vec()).expect("sends");
    assert!(window.receive(), "a scribble is refused, not a panic");
}

/// Whether the window as laid out under `harness` draws a widget named `widget` anywhere.
fn draws(harness: &ui::headless::Driver, widget: &str) -> bool {
    let composition = harness.composition();
    let mut pending: Vec<&ui::composition::Composed> = std::iter::once(&composition.root)
        .chain(&composition.layers)
        .collect();
    while let Some(node) = pending.pop() {
        if node.widget == widget {
            return true;
        }
        pending.extend(&node.children);
    }
    false
}

#[test]
fn a_batch_refused_after_the_window_showed_a_view_keeps_the_error_state_through_later_frames() {
    let (mut app, mut window) = window();
    // A shell with its sidebar beside the page, as the gallery's.
    send(&mut app, &chooser_page(Vec::new()));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    assert!(draws(&harness, "NavShell"), "the shell is drawn first");
    // A later batch breaks the protocol (here a detail of a component the toolkit lacks; in the
    // gallery, a prop a component does not declare): the window refuses it and everything after.
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Detail,
            target: note("a"),
            tree: UiNode::empty("ui.NoSuchComponent", "detail"),
            front: None,
            capture_protected: false,
        }],
    );
    assert!(window_of(&mut harness).receive());
    assert!(
        window_of(&mut harness).failed().is_some(),
        "the batch is refused"
    );
    // The frames after it lay the window out again. The error state stands: the window never
    // goes back to the page it showed before, which would look alive while it takes nothing.
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    harness.resize((1100, 800)).expect("lays out");
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    assert!(
        window_of(&mut harness).composed().is_none(),
        "nothing of the view is built again"
    );
    assert!(
        !draws(&harness, "NavShell"),
        "the shell it showed before is not drawn again"
    );
    assert!(
        draws(&harness, "EmptyState"),
        "the error state is what the window shows"
    );
}

fn catalogue_of(label: &str, shortcut: Option<&str>) -> Vec<u8> {
    catalogue_on("tasks:1", label, shortcut)
}

/// The published catalogue of `resource`'s one action, as the window receives it.
fn catalogue_on(resource: &str, label: &str, shortcut: Option<&str>) -> Vec<u8> {
    crate::catalogue::whole(&actions_on(resource, label, shortcut))
}

/// The one action `label` with `shortcut` of the resource `resource`, as the app surveys it.
fn actions_on(
    resource: &str,
    label: &str,
    shortcut: Option<&str>,
) -> Vec<tilo_actions::ActionDescriptor> {
    use tilo_actions::{ActionSpec, OperationKind, ResourceSpec};
    let mut spec = ActionSpec::operation(
        "new",
        label,
        OperationKind::Effect,
        "test.create",
        &serde_json::json!({}),
    )
    .unwrap();
    spec.type_mut().state.shortcut = shortcut.map(str::to_owned);
    let resource = ResourceSpec::new(resource, "test.tasks", "Tasks").with_action(spec);
    tilo_actions::api::survey(&[resource])
}

/// The window offers the actions its app publishes, as each change of its surface leaves
/// them: a change replaces the actions of the resources it names, with the key the app gives
/// them now, adds those of a resource that joined after the rest, and drops those of one the
/// app no longer offers.
#[test]
fn a_published_catalogue_is_what_the_windows_palette_offers() {
    let (mut app, mut window) = window();
    let offered = |window: &AppWindow| {
        window
            .actions()
            .iter()
            .map(|action| {
                (
                    action.address.resource.clone(),
                    action.action_label.clone(),
                    action.state.shortcut.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    let one = |resource: &str, label: &str, key: &str| {
        (resource.to_owned(), label.to_owned(), Some(key.to_owned()))
    };
    // The app's surface, as the broker and the window hold it, changed one step at a time.
    let mut held: Option<(
        Vec<tilo_actions::ActionDescriptor>,
        ::collaboration::SurfacePublication,
    )> = None;
    let mut publish = |app: &mut local::End, offers: Vec<tilo_actions::ActionDescriptor>| {
        let (delta, state) = ::collaboration::SurfacePublication::next(
            held.as_ref()
                .map(|(descriptors, state)| (state, descriptors.as_slice())),
            &offers,
        );
        held = Some((offers, state));
        send(
            app,
            &[ToUi::Actions(serde_json::to_vec(&delta).expect("encodes"))],
        );
    };
    publish(&mut app, actions_on("tasks:1", "New task", Some("Ctrl+n")));
    window.receive();
    assert_eq!(offered(&window), [one("tasks:1", "New task", "Ctrl+n")]);
    publish(
        &mut app,
        actions_on("tasks:1", "Create task", Some("Ctrl+enter")),
    );
    window.receive();
    assert_eq!(
        offered(&window),
        [one("tasks:1", "Create task", "Ctrl+enter")],
        "one action, relabeled in place"
    );
    publish(
        &mut app,
        [
            actions_on("tasks:2", "Add", Some("Ctrl+a")),
            actions_on("tasks:1", "Create task", Some("Ctrl+enter")),
        ]
        .concat(),
    );
    window.receive();
    assert_eq!(
        offered(&window),
        [
            one("tasks:1", "Create task", "Ctrl+enter"),
            one("tasks:2", "Add", "Ctrl+a"),
        ],
        "a resource that joined is offered after those offered before it"
    );
    publish(&mut app, actions_on("tasks:1", "New task", Some("Ctrl+n")));
    window.receive();
    assert_eq!(
        offered(&window),
        [one("tasks:1", "New task", "Ctrl+n")],
        "a resource the app no longer offers takes its actions with it"
    );
}

/// The window declares each published action as the app declared it — what it takes, and whether it
/// can run now — because that is what its palette lists by.
#[test]
fn the_windows_catalogue_keeps_what_an_action_takes_and_whether_it_can_run() {
    use tilo_actions::{ActionParam, ActionSpec, ExecutionLocus, ParamType, Pick, ResourceSpec};
    let spec = ActionSpec::typed(
        "remove",
        "Remove",
        "Remove",
        ExecutionLocus::ClientLocal,
        vec![
            ActionParam::required("task", ParamType::Object, "task: Task").picking(
                Pick::Resource {
                    kind: "test.tasks.Task".to_owned(),
                },
            ),
        ],
        |_args| tilo_actions::EncodedAction {
            type_id: "test.create".to_owned(),
            payload: Vec::new(),
        },
    )
    .unavailable("nothing_selected", "Choose a task first");
    let resource = ResourceSpec::new("tasks:1", "test.tasks", "Tasks").with_action(spec);
    let published = crate::catalogue::whole(&tilo_actions::api::survey(&[resource]));

    let (mut app, mut window) = window();
    send(&mut app, &[ToUi::Actions(published)]);
    window.receive();
    let catalogue = window.catalogue();
    let action = &catalogue
        .first()
        .and_then(|resource| resource.actions.first())
        .expect("the app's action is declared for the window");
    assert!(
        !action.takes_a_row_answer(),
        "a task is picked where tasks are, not typed into a row"
    );
    assert!(
        !action.contract.availability.is_available(),
        "and the app says it cannot run now"
    );
}

/// An action the app asks a person nothing before it runs still takes the arguments it declares:
/// their press runs it as it stands, and an agent or the palette gives it the query it searches
/// with. The window offers the parameters the app published, and no form before a press.
#[test]
fn the_windows_catalogue_keeps_the_arguments_an_action_is_asked_nothing_for() {
    use tilo_actions::{
        ActionArgs, ActionInput, ActionParam, ActionSpec, ExecutionLocus, ParamType, ResourceSpec,
    };
    let spec = ActionSpec::typed(
        "search",
        "Search",
        "Search",
        ExecutionLocus::ClientLocal,
        vec![ActionParam::optional_owned(
            "query",
            ParamType::Text,
            "query: Text; when left out, `youtube.search_text` as it is when invoked",
        )],
        |_args| tilo_actions::EncodedAction {
            type_id: "test.search".to_owned(),
            payload: Vec::new(),
        },
    )
    .with_immediate_per_target();
    let resource = ResourceSpec::new("youtube:1", "test.youtube", "YouTube").with_action(spec);
    let published = crate::catalogue::whole(&tilo_actions::api::survey(&[resource]));

    let (mut app, mut window) = window();
    send(&mut app, &[ToUi::Actions(published)]);
    window.receive();
    let action = &window
        .catalogue()
        .first()
        .and_then(|resource| resource.actions.first())
        .expect("the app's action is declared for the window")
        .clone();
    assert!(
        matches!(action.input(), ActionInput::Immediate(_)),
        "a press asks the person nothing"
    );
    assert_eq!(
        action
            .params()
            .iter()
            .map(|param| (&*param.name, param.ty, param.required))
            .collect::<Vec<_>>(),
        [("query", ParamType::Text, false)],
        "the query is the caller's to give"
    );
    let given = serde_json::json!({ "query": "compositor" })
        .as_object()
        .cloned()
        .expect("an object");
    assert!(
        ActionArgs::bind_json(action.params(), &given).is_ok(),
        "a caller's query binds against what the window offers"
    );
}

/// The window's own check of a press decides the need the app declared for the action: an
/// undoable change of the workspace's records stays one, which an editor makes, and an outside
/// effect stays one, which asks them first.
#[test]
fn the_windows_catalogue_keeps_what_an_action_needs() {
    use tilo_actions::{ActionKind, ActionSpec, OperationKind, ResourceSpec};
    let declared = |id: &str, kind: ActionKind| {
        let mut spec = ActionSpec::operation(
            id,
            id,
            OperationKind::Effect,
            "test.create",
            &serde_json::json!({}),
        )
        .unwrap();
        spec.type_mut().contract.kind = kind;
        spec
    };
    let resource = ResourceSpec::new("mail:1", "test.mail.Thread", "Thread")
        .with_action(declared("reply", ActionKind::Undoable))
        .with_action(declared("send", ActionKind::Outside));
    let published = crate::catalogue::whole(&tilo_actions::api::survey(&[resource]));

    let (mut app, mut window) = window();
    send(&mut app, &[ToUi::Actions(published)]);
    window.receive();
    let catalogue = window.catalogue();
    let need = |id: &str| {
        catalogue
            .iter()
            .flat_map(|resource| &resource.actions)
            .find(|action| action.id == id)
            .unwrap_or_else(|| panic!("{id} is declared for the window"))
            .contract
            .need()
            .kind
    };
    assert_eq!(need("reply"), ActionKind::Undoable);
    assert_eq!(need("send"), ActionKind::Outside);
}

fn keys_menu(keys: &[&str]) -> Vec<ToUi> {
    let mut button = UiNode::empty("ui.Button", "archive");
    button
        .props
        .insert("label".to_owned(), Value::text("Archive"));
    button.props.insert(
        "keys".to_owned(),
        Value::List(keys.iter().map(|key| Value::text(*key)).collect()),
    );
    button
        .events
        .insert("press".to_owned(), wire::Event::default());
    let mut shell = UiNode::empty("ui.NavShell", "shell");
    let mut actions = UiNode::empty("part", "actions");
    actions
        .props
        .insert("name".to_owned(), Value::text("actions"));
    actions.children.push(button);
    shell.children.push(actions);
    vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: shell,
        front: None,
        capture_protected: false,
    }]
}

fn keyed_menu(key: &str) -> Vec<ToUi> {
    let mut button = UiNode::empty("ui.Button", "archive");
    button
        .props
        .insert("label".to_owned(), Value::text("Archive"));
    button.props.insert("key".to_owned(), Value::text(key));
    button
        .events
        .insert("press".to_owned(), wire::Event::default());
    let mut shell = UiNode::empty("ui.NavShell", "shell");
    let mut actions = UiNode::empty("part", "actions");
    actions
        .props
        .insert("name".to_owned(), Value::text("actions"));
    actions.children.push(button);
    shell.children.push(actions);
    vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: shell,
        front: None,
        capture_protected: false,
    }]
}

/// A press that answers a control says the control's rect in the window: a question the call it
/// makes raises stands beside that control, never over it. A key says where the control it
/// answered stands, and a click where the button under the pointer stands.
#[test]
#[allow(
    clippy::cast_possible_truncation,
    reason = "a control's place in a window is a few thousand pixels at most"
)]
fn a_press_says_where_the_control_it_answered_stands() {
    const DECLARED: u32 = 41;
    const FOCUSED: u32 = 42;
    const CLICKED: u32 = 43;
    let area = |rect: ui::kurbo::Rect| tilo_actions::remote::asked::PressRect {
        x: rect.x0.round() as i32,
        y: rect.y0.round() as i32,
        w: rect.width().round() as i32,
        h: rect.height().round() as i32,
    };
    let mut archive = UiNode::empty("ui.Button", "archive");
    archive
        .props
        .insert("label".to_owned(), Value::text("Archive"));
    archive
        .props
        .insert("key".to_owned(), Value::text("Ctrl+Enter"));
    archive
        .events
        .insert("press".to_owned(), wire::Event::default());
    let mut page = UiNode::empty("stack", "page");
    page.children.push(archive);
    let (mut app, mut harness) = drawn(&[ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: page,
        front: None,
        capture_protected: false,
    }]);
    let button = rect_of(drawn_window(&mut harness).body.as_ref(), "archive")
        .expect("the button is laid out");
    tilo_ui_base::press::note(DECLARED);
    press(&mut harness, &["command"], "Enter");
    assert_eq!(fired(&mut app).len(), 1, "the key pressed the button");
    assert_eq!(
        tilo_actions::remote::press_points::of(DECLARED),
        Some(area(button)),
        "the key's press stands at the button it pressed"
    );

    // A click on the same button says the same: the rect of the control the pointer answered,
    // which the window knows though the compositor only saw where the pointer was.
    tilo_ui_base::press::note(CLICKED);
    harness.click_named("archive").expect("the button is drawn");
    harness.relayout();
    assert_eq!(
        tilo_actions::remote::press_points::of(CLICKED),
        Some(area(button)),
        "the click's press stands at the button it pressed"
    );

    let (_app, mut harness) = drawn(&bound_page("ui.TextInput", &[], Value::text("hello")));
    harness.click_named("field").expect("the field is drawn");
    harness.relayout();
    let field =
        rect_of(drawn_window(&mut harness).body.as_ref(), "field").expect("the field is laid out");
    tilo_ui_base::press::note(FOCUSED);
    harness.key("Enter");
    assert_eq!(
        tilo_actions::remote::press_points::of(FOCUSED),
        Some(area(field)),
        "a key no control declares stands at the control the keyboard is in"
    );
}

#[test]
fn a_declared_shortcut_runs_the_action_through_its_button() {
    let (mut app, mut window) = window();
    send(&mut app, &keyed_menu("Ctrl+Enter"));
    window.receive();
    assert!(
        window.failed().is_none(),
        "the view was taken: {:?}",
        window.failed()
    );
    assert!(
        window.composed().is_some_and(|tree| shortcut_action_where(
            tree,
            None,
            &tilo_ui_base::platform::Shortcut::from("Ctrl+Enter")
        )
        .is_some()),
        "the composed shell carries the declared shortcut: {:#?}",
        window.composed()
    );
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 700));
    // The action's own `key:` names its shortcut: its modifiers with its key, and neither half on
    // its own, nor another modifier held with it.
    press(&mut harness, &["command"], "Enter");
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "archive".to_owned(),
            event: "press".to_owned(),
            value: None,
            gesture: None,
        }],
        "the press ran the declared action, through its button"
    );
    for (modifiers, key) in [(&[][..], "Enter"), (&["command"][..], "E")] {
        press(&mut harness, modifiers, key);
        assert!(
            fired(&mut app).is_empty(),
            "{modifiers:?}+{key} is not the action's shortcut"
        );
    }
    press(&mut harness, &["command", "shift"], "Enter");
    assert!(
        fired(&mut app).is_empty(),
        "a modifier the shortcut does not name is another press"
    );
}

/// A window showing `doc` whose bar holds `menu` under its `actions` part, and `content` in it.
fn menu_page(menu: UiNode, content: Vec<UiNode>) -> Vec<ToUi> {
    let mut shell = UiNode::empty("ui.NavShell", "shell");
    let mut actions = UiNode::empty("part", "actions");
    actions
        .props
        .insert("name".to_owned(), Value::text("actions"));
    actions.children.push(menu);
    shell.children.push(actions);
    let mut content_part = UiNode::empty("part", "content");
    content_part
        .props
        .insert("name".to_owned(), Value::text("content"));
    content_part.children = content;
    shell.children.push(content_part);
    vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: shell,
        front: None,
        capture_protected: false,
    }]
}

/// A `File` menu button, named `key`.
fn file_menu(key: &str) -> UiNode {
    let mut menu = UiNode::empty(&kind("MenuButton"), key);
    menu.props.insert("label".to_owned(), Value::text("File"));
    menu
}

/// A file menu whose commands are the menu item nodes the view wrote: Save as… on Ctrl+Shift+S.
fn save_menu() -> UiNode {
    let mut item = UiNode::empty(&kind("MenuItem"), "file#save");
    item.props
        .insert("label".to_owned(), Value::text("Save as…"));
    item.props
        .insert("key".to_owned(), Value::text("Ctrl+Shift+S"));
    item.events
        .insert("choose".to_owned(), wire::Event::default());
    let mut menu = file_menu("file");
    menu.children.push(item);
    menu
}

/// A menu item's key is the window's while the window has the keyboard, not only while its menu
/// is open: the closed menu's command runs, on what the window shows, as choosing it does.
#[test]
fn a_closed_menus_command_answers_its_key() {
    let (mut app, mut harness) = drawn(&menu_page(save_menu(), Vec::new()));
    press(&mut harness, &["command", "shift"], "S");
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "file#save".to_owned(),
            event: "choose".to_owned(),
            value: None,
            gesture: None,
        }],
        "the closed menu's command ran on its key"
    );
}

/// The weeks either side of the one the window shows, as Calendar's Jump menu offers them: Up and
/// Down run them with the menu shut, from whichever view the window shows.
#[test]
fn a_jump_menus_weeks_answer_up_and_down_with_the_menu_shut() {
    let item = |key: &str, label: &str, key_name: &str| {
        let mut item = UiNode::empty(&kind("MenuItem"), key);
        item.props.insert("label".to_owned(), Value::text(label));
        item.props.insert("key".to_owned(), Value::text(key_name));
        item.events
            .insert("choose".to_owned(), wire::Event::default());
        item
    };
    let mut menu = file_menu("jump");
    menu.props.insert("label".to_owned(), Value::text("Jump"));
    menu.children
        .push(item("jump#previous", "Previous week", "ArrowUp"));
    menu.children
        .push(item("jump#next", "Next week", "ArrowDown"));
    let (mut app, mut harness) = drawn(&menu_page(menu, Vec::new()));
    press(&mut harness, &[], "ArrowUp");
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "jump#previous".to_owned(),
            event: "choose".to_owned(),
            value: None,
            gesture: None,
        }],
        "Up runs the week before"
    );
    answer_presses(&mut app, &mut harness);
    press(&mut harness, &[], "ArrowDown");
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "jump#next".to_owned(),
            event: "choose".to_owned(),
            value: None,
            gesture: None,
        }],
        "Down runs the week after"
    );
}

/// The commands a control offers (`ui.MenuButton(actions: actions(r))`, a bar's) register their
/// keys the same way: the value names the key and the event that runs it, and the press runs it
/// with the menu closed.
#[test]
fn a_menus_offered_commands_answer_their_keys_with_the_menu_closed() {
    let mut menu = file_menu("file");
    menu.props.insert(
        "actions".to_owned(),
        Value::List(vec![Value::Action(wire::Offered {
            label: "Save as…".to_owned(),
            key: Some("Ctrl+Shift+S".to_owned()),
            event: "items.0".to_owned(),
            ..wire::Offered::default()
        })]),
    );
    let (mut app, mut harness) = drawn(&menu_page(menu, Vec::new()));
    press(&mut harness, &["command", "shift"], "S");
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "file".to_owned(),
            event: "items.0".to_owned(),
            value: None,
            gesture: None,
        }],
        "the offered command ran on its key with the menu closed"
    );
}

/// A field's own keys are the field's: a plain key a menu item declares types into the field
/// while the keyboard is in it, and the menu's command waits; a chord that types nothing is the
/// window's all the same.
#[test]
fn a_fields_own_keys_edit_its_text_before_a_menus_key_runs() {
    let mut item = UiNode::empty(&kind("MenuItem"), "file#toggle");
    item.props
        .insert("label".to_owned(), Value::text("Toggle the terminal"));
    item.props.insert("key".to_owned(), Value::text("t"));
    item.events
        .insert("choose".to_owned(), wire::Event::default());
    let mut menu = file_menu("file");
    let mut chord = UiNode::empty(&kind("MenuItem"), "file#save");
    chord
        .props
        .insert("label".to_owned(), Value::text("Save as…"));
    chord
        .props
        .insert("key".to_owned(), Value::text("Ctrl+Shift+S"));
    chord
        .events
        .insert("choose".to_owned(), wire::Event::default());
    menu.children.push(item);
    for key in ["Ctrl+A", "Ctrl+C", "Ctrl+X", "Ctrl+V"] {
        let mut edit = UiNode::empty(&kind("MenuItem"), &format!("file#{key}"));
        edit.props.insert("label".to_owned(), Value::text(key));
        edit.props.insert("key".to_owned(), Value::text(key));
        edit.events
            .insert("choose".to_owned(), wire::Event::default());
        menu.children.push(edit);
    }
    menu.children.push(chord);
    let mut field = UiNode::empty("ui.TextInput", "field");
    field.binding = Some(crate::Binding {
        field: Some(("doc/notes:a".to_owned(), "field".to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: "Field".to_owned(),
    });
    field.props.insert("bind".to_owned(), Value::text("value"));
    let mut page = menu_page(menu, vec![field]);
    page.push(ToUi::Bound {
        level: Level::Root,
        key: "field".to_owned(),
        value: Value::text("Q3 plan"),
        acked: 0,
    });
    let (mut app, mut harness) = drawn(&page);
    harness.click_named("field").expect("the title is drawn");
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_control().as_deref(),
        Some("field"),
        "the keyboard is in the title"
    );
    harness.key("End");
    press(&mut harness, &[], "t");
    assert_eq!(
        shown_value(&harness, "Field").as_deref(),
        Some("Q3 plant"),
        "the plain key typed into the field"
    );
    assert!(
        fired(&mut app).is_empty(),
        "the menu's plain key ran no command while the field holds it"
    );
    press(&mut harness, &["command"], "a");
    harness.type_text("Archive");
    harness.relayout();
    assert_eq!(shown_value(&harness, "Field").as_deref(), Some("Archive"));
    for key in ["c", "x", "v"] {
        press(&mut harness, &["command"], key);
    }
    assert!(
        fired(&mut app).is_empty(),
        "field edits must not act on files"
    );
    press(&mut harness, &["command", "shift"], "S");
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "file#save".to_owned(),
            event: "choose".to_owned(),
            value: None,
            gesture: None,
        }],
        "a chord that types nothing is the window's, the field in the way or not"
    );
}

/// A control that names several keys answers each of them, and only them.
#[test]
fn a_control_declares_keys_that_all_press_it() {
    let (mut app, mut window) = window();
    send(&mut app, &keys_menu(&["Right", "Space"]));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 700));
    for key in ["Right", "Space"] {
        press(&mut harness, &[], key);
        let fired: Vec<ToApp> = sent(&mut app)
            .into_iter()
            .filter(|message| matches!(message, ToApp::Fire { .. }))
            .collect();
        assert_eq!(fired.len(), 1, "{key} presses the control: {fired:?}");
        answer_presses(&mut app, &mut harness);
    }
    press(&mut harness, &[], "Left");
    let fired: Vec<ToApp> = sent(&mut app)
        .into_iter()
        .filter(|message| matches!(message, ToApp::Fire { .. }))
        .collect();
    assert!(
        fired.is_empty(),
        "a key it does not name presses nothing: {fired:?}"
    );
}

/// The keys the window's published surface names for its action `action`, as the palette lists it.
fn palette_keys(window: &AppWindow, action: &str) -> Option<String> {
    fn find<'a>(
        specs: &'a [tilo_actions::ResourceSpec],
        action: &str,
    ) -> Option<&'a tilo_actions::ActionSpec> {
        specs.iter().find_map(|spec| {
            spec.actions
                .iter()
                .find(|offered| offered.id == action)
                .or_else(|| find(&spec.children, action))
        })
    }
    let shown = ui::widget::resources::PublishesResources::resources(
        window,
        &ui::automerge::AutoCommit::new(),
    );
    find(&shown, action)
        .expect("the window publishes the action")
        .state
        .shortcut
        .clone()
}

/// A command the person moved to other keys runs on those, through the control the app declared
/// it on, and no longer on the keys the app gave it; one moved off every key runs on none.
#[test]
fn a_moved_command_runs_on_its_new_keys_and_not_on_the_apps() {
    let (mut app, mut window) = window();
    let mut page = keyed_menu("Ctrl+Enter");
    page.push(ToUi::Actions(catalogue_on(
        "doc",
        "Archive",
        Some("Ctrl+Enter"),
    )));
    send(&mut app, &page);
    window.receive();
    window.set_moved_commands(vec![(
        "new".to_owned(),
        Some("Ctrl+Shift+Enter".to_owned()),
    )]);
    assert_eq!(
        window.command_keys("new").as_deref(),
        Some("Ctrl+Shift+Enter")
    );
    assert_eq!(
        palette_keys(&window, "new").as_deref(),
        Some("Ctrl+Shift+Enter"),
        "the palette names the keys the command is on now"
    );
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 700));
    press(&mut harness, &["command"], "Enter");
    assert!(
        fired(&mut app).is_empty(),
        "the keys the app gave the command are not its any more"
    );
    press(&mut harness, &["command", "shift"], "Enter");
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "archive".to_owned(),
            event: "press".to_owned(),
            value: None,
            gesture: None,
        }],
        "the new keys run the command through the button the app declared it on"
    );
    // The app ran it: keys nothing takes no longer wait for its answer.
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    drawn_window(&mut harness).receive();

    drawn_window(&mut harness).set_moved_commands(vec![("new".to_owned(), None)]);
    assert_eq!(
        palette_keys(drawn_window(&mut harness), "new"),
        None,
        "a command on no keys names none"
    );
    for (modifiers, key) in [
        (&["command"][..], "Enter"),
        (&["command", "shift"][..], "Enter"),
    ] {
        press(&mut harness, modifiers, key);
        assert!(
            fired(&mut app).is_empty(),
            "{modifiers:?}+{key}: a command on no keys runs on none"
        );
    }
    drawn_window(&mut harness).set_moved_commands(Vec::new());
    press(&mut harness, &["command"], "Enter");
    assert_eq!(
        fired(&mut app).len(),
        1,
        "put back, it runs on the app's keys"
    );
}

/// A plain key is a shortcut too, and a press with any modifier held is another.
#[test]
fn a_plain_declared_key_sessions_it_alone() {
    let (mut app, mut window) = window();
    send(&mut app, &keyed_menu("e"));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 700));
    harness.set_modifiers(&["command".to_owned()]);
    harness.key("e");
    harness.set_modifiers(&[]);
    {
        let window = harness
            .root_widget_mut()
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<AppWindow>())
            .expect("the window");
        window.flush();
    }
    assert!(
        fired(&mut app).is_empty(),
        "the command key is not the plain key"
    );
    harness.key("e");
    {
        let window = harness
            .root_widget_mut()
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<AppWindow>())
            .expect("the window");
        window.flush();
    }
    let fired: Vec<ToApp> = sent(&mut app)
        .into_iter()
        .filter(|message| matches!(message, ToApp::Fire { .. }))
        .collect();
    assert_eq!(fired.len(), 1, "the plain key ran it: {fired:?}");
    // A key no offered action declares is not the window's: typing and chords pass through.
    harness.key("q");
    {
        let window = harness
            .root_widget_mut()
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<AppWindow>())
            .expect("the window");
        window.flush();
    }
    let fired: Vec<ToApp> = sent(&mut app)
        .into_iter()
        .filter(|message| matches!(message, ToApp::Fire { .. }))
        .collect();
    assert!(fired.is_empty(), "`q` declares nothing: {fired:?}");
}

/// A window showing `doc` with a shell and nothing else: no control declares a key, so a key the
/// window answers is answered by the action it published.
fn plain_page() -> Vec<ToUi> {
    vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: UiNode::empty("ui.NavShell", "shell"),
        front: None,
        capture_protected: false,
    }]
}

#[test]
fn back_reaches_the_root_view_until_a_document_is_opened_over_it() {
    tilo_ui_base::i18n::I18nManager::init("en-US");
    let mut tree = UiNode::empty(&kind("NavShell"), "shell");
    tree.props.insert("title".to_owned(), Value::text("Books"));
    tree.props
        .insert("can_go_back".to_owned(), Value::Bool(true));
    tree.events
        .insert("back".to_owned(), crate::Event::default());
    let mut body = UiNode::empty(PART, "shell#content");
    body.props.insert("name".to_owned(), Value::text("content"));
    body.children.push(UiNode::empty("ui.Scroll", "scroll"));
    tree.children.push(body);
    let (mut app, mut harness) = drawn(&[ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree,
        front: None,
        capture_protected: false,
    }]);
    let messages = press_named(&mut app, &mut harness, "Back");
    assert!(messages.iter().any(|message| matches!(
        message, ToApp::Fire { level: Level::Root, key, event, .. }
            if key == "shell" && event == "back"
    )));
    assert!(
        !messages
            .iter()
            .any(|message| matches!(message, ToApp::Back))
    );

    open_page(
        &mut app,
        &mut harness,
        &drafting_page(Level::Detail, note("b")),
    );
    let messages = press_named(&mut app, &mut harness, "Back");
    assert!(
        messages
            .iter()
            .any(|message| matches!(message, ToApp::Back))
    );
}

/// The actions the window asked the app to run, as the app heard them.
fn ran_actions(app: &mut local::End) -> Vec<ToApp> {
    sent(app)
        .into_iter()
        .filter(|message| matches!(message, ToApp::Invoke { .. }))
        .collect()
}

/// A key is a binding to an action: a chord the app published for the resource its window shows runs
/// that action by its address, as the palette runs it, whether or not the view draws a control for
/// it — and a chord published for another resource is no key of this window's.
#[test]
fn a_published_key_runs_its_action_by_address() {
    let mut page = plain_page();
    page.push(ToUi::Actions(catalogue_on(
        "doc",
        "Archive",
        Some("Ctrl+e"),
    )));
    let (mut app, mut harness) = drawn(&page);
    press(&mut harness, &["command"], "E");
    assert_eq!(
        ran_actions(&mut app),
        [ToApp::Invoke {
            address: tilo_actions::ActionAddress::new("doc", "new"),
            argument: None,
            by: wire::InvokedBy::Unproven,
        }],
        "the published chord ran the action, as the palette runs it"
    );
    // A press of anything else runs nothing.
    press(&mut harness, &["command"], "Q");
    press(&mut harness, &[], "e");
    assert!(
        ran_actions(&mut app).is_empty(),
        "no other press is the action's key"
    );
}

/// A key published for a resource the window does not show is no key here: a window answers the
/// actions of what it shows, never another window's (which is why an unfocused window, whose keys
/// the desktop routes elsewhere, runs nothing).
#[test]
fn a_key_of_another_resource_runs_nothing() {
    let mut page = plain_page();
    page.push(ToUi::Actions(catalogue_on(
        "tasks:1",
        "Archive",
        Some("Ctrl+e"),
    )));
    let (mut app, mut harness) = drawn(&page);
    press(&mut harness, &["command"], "E");
    assert!(
        ran_actions(&mut app).is_empty(),
        "the chord belongs to another resource's window"
    );
}

/// The window's primary action is where a person comes to add a list's next item: run from the bar
/// with nothing typed, it puts the keyboard in the list's entry, which declares the action's key,
/// instead of making an item nobody typed, whether it is chosen from the window's catalogue or
/// pressed where it is.
#[test]
fn the_primary_action_puts_the_keyboard_in_the_entry_that_declares_its_key() {
    use wire::Event;
    let mut page = bound_page(
        "ui.TextInput",
        &[
            ("key", Value::text("Ctrl+n")),
            ("entry", Value::Bool(true)),
            ("placeholder", Value::text("New task")),
        ],
        Value::text(""),
    );
    // The window's bar, with the primary action's button in it.
    let mut button = UiNode::empty("ui.Button", "bar");
    button
        .props
        .insert("label".to_owned(), Value::text("New task"));
    button.props.insert("key".to_owned(), Value::text("Ctrl+n"));
    button
        .props
        .insert("role".to_owned(), Value::text("primary"));
    button.events.insert("press".to_owned(), Event::default());
    if let Some(ToUi::Open { tree, .. }) = page.first_mut() {
        tree.children.insert(0, button);
    }
    page.push(ToUi::Actions(catalogue_of("New task", Some("Ctrl+n"))));
    let (mut app, mut harness) = drawn(&page);
    let made = |app: &mut _| -> Vec<ToApp> {
        told(app)
            .into_iter()
            .filter(|message| matches!(message, ToApp::Invoke { .. } | ToApp::Fire { .. }))
            .collect()
    };
    let address = tilo_actions::ActionAddress::new("tasks:1", "new");
    drawn_window(&mut harness).invoke_action(address, None, None);
    let ran = made(&mut app);
    assert!(ran.is_empty(), "nothing is made until it is typed: {ran:?}");
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("field"),
        "the keyboard is in the entry, where the item is typed"
    );
    // Pressed where it stands, the bar's button leads the person there too.
    drawn_window(&mut harness).act(UiEvent::Press("bar".to_owned()));
    drawn_window(&mut harness).flush();
    let ran = made(&mut app);
    assert!(
        ran.is_empty(),
        "the press makes no item nobody typed: {ran:?}"
    );
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("field"),
        "and it leaves the keyboard in the entry"
    );
}

fn press(harness: &mut ui::headless::Driver, modifiers: &[&str], key: &str) {
    let modifiers: Vec<String> = modifiers.iter().map(|name| (*name).to_owned()).collect();
    harness.set_modifiers(&modifiers);
    harness.key(key);
    harness.set_modifiers(&[]);
    drawn_window(harness).flush();
}

fn shown_value(harness: &ui::headless::Driver, name: &str) -> Option<String> {
    let named = node_named(harness, name);
    harness
        .a11y_nodes()
        .into_iter()
        .find(|(id, _)| *id == named)
        .and_then(|(_, node)| node.value().map(str::to_owned))
}

/// A header field that opts into selection takes a replacement from elsewhere in the window
/// and again from the field itself. Only Enter sends the value.
#[test]
fn a_fields_shortcut_selects_its_text_on_first_and_repeated_focus() {
    let mut field = named_field("location", "Location");
    field.props.insert("key".to_owned(), Value::text("Ctrl+L"));
    field
        .props
        .insert("select_on_key".to_owned(), Value::Bool(true));
    field
        .events
        .insert("submit".to_owned(), wire::Event::default());
    let (mut app, mut harness) = drawn(&[
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: shell_node(
                "shell",
                &[],
                vec![
                    ("leading", vec![field]),
                    ("content", vec![named_field("editor", "Editor")]),
                ],
            ),
            front: None,
            capture_protected: false,
        },
        ToUi::Bound {
            level: Level::Root,
            key: "location".to_owned(),
            value: Value::text("First location"),
            acked: 0,
        },
        ToUi::Bound {
            level: Level::Root,
            key: "editor".to_owned(),
            value: Value::text("My notes"),
            acked: 0,
        },
    ]);
    harness.click_named("editor").unwrap();
    harness.relayout();
    for replacement in ["north", "south"] {
        press(&mut harness, &["command"], "l");
        harness.relayout();
        assert_eq!(
            drawn_window(&mut harness).focused_field().as_deref(),
            Some("location")
        );
        assert!(
            fired(&mut app).is_empty(),
            "the shortcut leaves the draft unsent"
        );
        type_without_a_frame(&mut harness, replacement);
        drawn_window(&mut harness).flush();
        harness.relayout();
        assert_eq!(field_text(&harness, "Location"), replacement);
        assert_eq!(field_text(&harness, "Editor"), "My notes");
    }
    harness.key("Enter");
    drawn_window(&mut harness).flush();
    assert!(matches!(
        &fired(&mut app)[..],
        [ToApp::Fire { key, event, value: Some(Value::Text(text)), .. }]
            if key == "location" && event == "submit" && text == "south"
    ));
}

/// The entry a list's next item is typed in declares the primary action's key: pressed there, the
/// key commits what was typed through the entry's own submit, instead of making an empty item.
#[test]
fn the_primary_actions_key_in_the_entry_commits_what_was_typed() {
    use wire::Event;
    let mut page = bound_page(
        "ui.TextInput",
        &[
            ("key", Value::text("Ctrl+n")),
            ("entry", Value::Bool(true)),
            ("placeholder", Value::text("New task")),
        ],
        Value::text(""),
    );
    if let Some(ToUi::Open { tree, .. }) = page.first_mut() {
        tree.children[0]
            .events
            .insert("submit".to_owned(), Event::default());
        // The bar's own button for the same action.
        let mut button = UiNode::empty("ui.Button", "bar");
        button
            .props
            .insert("label".to_owned(), Value::text("New task"));
        button.props.insert("key".to_owned(), Value::text("Ctrl+n"));
        button.events.insert("press".to_owned(), Event::default());
        tree.children.insert(0, button);
    }
    page.push(ToUi::Actions(catalogue_of("New task", Some("Ctrl+n"))));
    let (mut app, mut harness) = drawn(&page);
    drawn_window(&mut harness).invoke_action(
        tilo_actions::ActionAddress::new("tasks:1", "new"),
        None,
        None,
    );
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("field"),
        "the primary action put the keyboard in the entry"
    );
    harness.type_text("Buy milk");
    press(&mut harness, &["command"], "n");
    let told = told(&mut app);
    let fires: Vec<ToApp> = told
        .iter()
        .filter(|message| matches!(message, ToApp::Fire { .. }))
        .cloned()
        .collect();
    assert_eq!(
        fires,
        [ToApp::Fire {
            level: Level::Root,
            key: "field".to_owned(),
            event: "submit".to_owned(),
            value: Some(Value::text("Buy milk")),
            gesture: None,
        }],
        "the key committed the item typed in the entry, as its own Enter does: {told:?}"
    );
}

/// Two items of a list each declare the key that completes them: the press completes the item the
/// keyboard is on, not the first one the window shows.
#[test]
fn a_press_runs_the_action_of_the_item_the_keyboard_is_on() {
    use wire::Event;
    let mut page = UiNode::empty("stack", "page");
    let mut page_open = Vec::new();
    for (key, name) in [("a", "First"), ("b", "Second")] {
        let mut item = UiNode::empty("stack", key);
        let mut complete = UiNode::empty("ui.Button", &format!("{key}#complete"));
        complete
            .props
            .insert("label".to_owned(), Value::text("Complete"));
        complete
            .props
            .insert("key".to_owned(), Value::text("Ctrl+Enter"));
        complete.events.insert("press".to_owned(), Event::default());
        let mut title = UiNode::empty("ui.TextInput", &format!("{key}#title"));
        title.binding = Some(crate::Binding {
            field: Some((format!("doc/tasks:{key}"), "title".to_owned())),
            kind: Some("tasks.Task".to_owned()),
            name: name.to_owned(),
        });
        title
            .props
            .insert("placeholder".to_owned(), Value::text(name));
        item.children.push(complete);
        item.children.push(title);
        page.children.push(item);
        page_open.push(ToUi::Bound {
            level: Level::Root,
            key: format!("{key}#title"),
            value: Value::text(format!("{name} task")),
            acked: 0,
        });
    }
    let mut open = vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: page,
        front: None,
        capture_protected: false,
    }];
    open.extend(page_open);
    let (mut app, mut harness) = drawn(&open);
    harness
        .click_named("b#title")
        .expect("the second item's title is drawn");
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_control().as_deref(),
        Some("b#title"),
        "the keyboard is in the second item's title"
    );
    press(&mut harness, &["command"], "Enter");
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "b#complete".to_owned(),
            event: "press".to_owned(),
            value: None,
            gesture: None,
        }],
        "the press completed the item the keyboard is on, not the first one"
    );
}

/// A field's own keys are the field's: Delete edits the text the keyboard is in, and the action
/// that declares Delete runs only where no field has the keyboard.
#[test]
fn a_fields_own_keys_edit_its_text_before_any_action_declares_them() {
    use wire::Event;
    let mut page = bound_page(
        "ui.TextInput",
        &[("placeholder", Value::text("Title"))],
        Value::text("Q3 plan"),
    );
    if let Some(ToUi::Open { tree, .. }) = page.first_mut() {
        let mut erase = UiNode::empty("ui.Button", "erase");
        erase
            .props
            .insert("label".to_owned(), Value::text("Delete"));
        erase.props.insert("key".to_owned(), Value::text("Delete"));
        erase.events.insert("press".to_owned(), Event::default());
        tree.children.push(erase);
    }
    let (mut app, mut harness) = drawn(&page);
    // With no field to type in, the key is the action's.
    harness.key("Delete");
    drawn_window(&mut harness).flush();
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "erase".to_owned(),
            event: "press".to_owned(),
            value: None,
            gesture: None,
        }],
        "the declared action runs where nothing takes typing"
    );
    // In the field, the same key edits the text it holds.
    harness.click_named("field").expect("the title is drawn");
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_control().as_deref(),
        Some("field"),
        "the click put the keyboard in the title"
    );
    harness.key("Home");
    harness.key("Delete");
    harness.relayout();
    assert_eq!(
        shown_value(&harness, "Field").as_deref(),
        Some("3 plan"),
        "Delete took the character out of the text the field holds"
    );
    assert!(
        fired(&mut app).is_empty(),
        "the key in the field ran no action"
    );
}

/// Refuse copies and wait for the test to release each paste so it can
/// deliver more input while the session is busy.
#[cfg(target_os = "linux")]
fn delayed_page_clipboard(
    requests: std::sync::mpsc::Sender<&'static str>,
    paste: std::sync::mpsc::Receiver<String>,
) -> crate::window::PageClipboard {
    use std::sync::{Arc, Mutex, mpsc};
    use tilo_process_services::clipboard::{ClipboardBackend, ClipboardTarget};

    struct Clipboard {
        requests: mpsc::Sender<&'static str>,
        paste: Mutex<mpsc::Receiver<String>>,
    }
    impl ClipboardBackend for Clipboard {
        fn set_text(&self, _: ClipboardTarget, _: &str) -> bool {
            self.requests.send("ordinary").unwrap();
            false
        }
        fn set_secret_text(&self, _: &str) -> bool {
            self.requests.send("private").unwrap();
            false
        }
        fn text(&self, _: ClipboardTarget) -> Option<String> {
            self.requests.send("paste").unwrap();
            let text = self
                .paste
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            self.requests.send("finished").unwrap();
            Some(text)
        }
        fn name(&self) -> &'static str {
            "test clipboard"
        }
    }

    crate::window::PageClipboard::new(
        Arc::new(Clipboard {
            requests,
            paste: Mutex::new(paste),
        }),
        |_| match tilo_ui_base::press::current() {
            Some(8) => Some(7),
            Some(9) => None,
            other => other,
        },
    )
}

/// Exercise the page window's real focused field rather than calling its
/// clipboard provider directly. A declined cut leaves the field alone, and
/// the answer to an old paste cannot overwrite a more recent edit.
#[cfg(target_os = "linux")]
#[test]
fn a_page_field_drops_a_late_paste_and_keeps_text_when_a_cut_is_refused() {
    use std::sync::mpsc;
    use tilo_process_services::process;

    let _scope = process::enter(
        &process::ProcessServices::null()
            .with_clipboard(tilo_process_services::clipboard::unavailable()),
    );
    let (requests, observed) = mpsc::channel();
    let (offer, paste) = mpsc::channel();
    let clipboard = delayed_page_clipboard(requests, paste);
    let field = bound_page(
        "ui.TextInput",
        &[
            ("key", Value::text("Ctrl+L")),
            ("select_on_key", Value::Bool(true)),
        ],
        Value::text("Original"),
    );
    let (mut app, mut driver) = drawn(&field);
    let (_second_app, mut second) = drawn(&field);
    for window in [drawn_window(&mut driver), drawn_window(&mut second)] {
        window.set_page_clipboard(clipboard.clone());
        window
            .page
            .borrow_mut()
            .replace(tilo_page_engine::PageSession::new(
                tilo_webview::test_engine::TestEngine::new(),
            ));
    }
    let key = |driver: &mut ui::headless::Driver, serial, letter| {
        tilo_ui_base::press::note(serial);
        press(driver, &["command"], letter);
        tilo_actions::remote::press_points::pressing(None);
        driver.relayout();
    };
    let heard = || {
        observed
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
    };
    key(&mut driver, 1, "l");
    // Neither a stamp left from the previous press nor a key without
    // its own compositor stamp may spend the current input serial.
    key(&mut driver, 8, "x");
    key(&mut driver, 9, "x");
    assert!(observed.try_recv().is_err());
    key(&mut driver, 2, "x");
    assert_eq!(heard(), "ordinary");
    assert_eq!(shown_value(&driver, "Field").as_deref(), Some("Original"));
    key(&mut driver, 3, "v");
    assert_eq!(heard(), "paste");
    // The first window still awaits a reply. A cut in a second one using
    // the same session cannot take that reply or discard the other text.
    key(&mut second, 4, "l");
    key(&mut second, 5, "x");
    assert_eq!(shown_value(&second, "Field").as_deref(), Some("Original"));
    assert!(observed.try_recv().is_err());
    driver.type_text("New typing");
    driver.relayout();
    offer.send("Stale paste".to_owned()).unwrap();
    assert_eq!(heard(), "finished");
    answer_presses(&mut app, &mut driver);
    driver.relayout();
    assert_eq!(shown_value(&driver, "Field").as_deref(), Some("New typing"));
    let window = drawn_window(&mut driver);
    window
        .page
        .borrow_mut()
        .replace(tilo_page_engine::PageSession::unavailable_private(
            "Private engine unavailable".to_owned(),
        ));
    key(&mut driver, 6, "l");
    key(&mut driver, 7, "x");
    assert_eq!(heard(), "private");
    assert_eq!(shown_value(&driver, "Field").as_deref(), Some("New typing"));
    assert!(observed.try_recv().is_err());
}

/// The keys a field uses to select stay the field's: select all, then typing replaces the text.
#[test]
fn a_fields_select_all_stays_in_the_field() {
    let (mut app, mut harness) = drawn(&bound_page(
        "ui.TextInput",
        &[("placeholder", Value::text("Title"))],
        Value::text("Q3 plan"),
    ));
    harness.click_named("field").expect("the title is drawn");
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_control().as_deref(),
        Some("field"),
        "the click put the keyboard in the title"
    );
    press(&mut harness, &["command"], "a");
    harness.type_text("Q4 plan");
    harness.relayout();
    assert_eq!(
        shown_value(&harness, "Field").as_deref(),
        Some("Q4 plan"),
        "select all, then typing replaced what the field held"
    );
    assert!(fired(&mut app).is_empty(), "the keys ran no action");
}

/// A caption a view places beside a field names it: the name the field found for itself — the
/// word of the record's field it edits, or the words it shows to type — is what a caption names
/// over, so a person reaches the field by the words they read beside it.
#[test]
fn a_caption_beside_a_field_names_it() {
    let mut field = UiNode::empty("ui.TextInput", "field");
    field.binding = Some(crate::Binding {
        field: Some(("doc/notes:a".to_owned(), "key".to_owned())),
        kind: Some("api-tester.Row".to_owned()),
        name: "Key".to_owned(),
    });
    field.props.insert("bind".to_owned(), Value::text("value"));
    field
        .props
        .insert("placeholder".to_owned(), Value::text("Header name"));
    let mut label = UiNode::empty("ui.Labelled", "label");
    label
        .props
        .insert("label".to_owned(), Value::text("Header name"));
    label.children.push(field);
    let mut page = UiNode::empty("stack", "page");
    page.children.push(label);
    let page = vec![
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: page,
            front: None,
            capture_protected: false,
        },
        ToUi::Bound {
            level: Level::Root,
            key: "field".to_owned(),
            value: Value::text(""),
            acked: 0,
        },
    ];
    let (_app, harness) = drawn(&page);
    node_named(&harness, "Header name");
}

fn bound_page(kind: &str, props: &[(&str, Value)], value: Value) -> Vec<ToUi> {
    bound_page_to(kind, props, value, "doc/notes:a")
}

/// [`bound_page`] whose field edits `target`: the same editor, the same key, another record.
fn bound_page_to(kind: &str, props: &[(&str, Value)], value: Value, target: &str) -> Vec<ToUi> {
    let mut control = UiNode::empty(kind, "field");
    control.binding = Some(crate::Binding {
        field: Some((target.to_owned(), "field".to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: "Field".to_owned(),
    });
    control
        .props
        .insert("bind".to_owned(), Value::text("value"));
    for (name, value) in props {
        control.props.insert((*name).to_owned(), value.clone());
    }
    let mut page = UiNode::empty("stack", "page");
    page.children.push(control);
    vec![
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: page,
            front: None,

            capture_protected: false,
        },
        ToUi::Bound {
            level: Level::Root,
            key: "field".to_owned(),
            value,
            acked: 0,
        },
    ]
}

fn drawn(page: &[ToUi]) -> (local::End, ui::headless::Driver) {
    let (mut app, mut window) = window();
    send(&mut app, page);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.relayout();
    (app, harness)
}

fn drawn_window(harness: &mut ui::headless::Driver) -> &mut AppWindow {
    harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<AppWindow>())
        .expect("the window")
}

/// The window, handed to `read` without marking the tree dirty: taking the root to change is what
/// says a change came, and a read is not one, so what the driver owes after it is the window's
/// own answer.
fn read_window<R>(harness: &mut ui::headless::Driver, read: impl FnOnce(&mut AppWindow) -> R) -> R {
    let mut answer = None;
    harness.change_root(|root| {
        let window = root
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<AppWindow>())
            .expect("the window");
        answer = Some(read(window));
        false
    });
    answer.expect("the window")
}

/// The app says it ran every press the window sent it, as an app does once it handled them
/// ([`ToUi::Took`]), and the window draws a frame on that answer.
fn answer_presses(app: &mut local::End, harness: &mut ui::headless::Driver) {
    let fired = drawn_window(harness).fired;
    send(app, &[ToUi::Took { fired }]);
    drawn_window(harness).receive();
    let _ = harness.poll_frame();
}

fn told(app: &mut local::End) -> Vec<ToApp> {
    sent(app)
        .into_iter()
        .filter(|message| !matches!(message, ToApp::Space { .. }))
        .collect()
}

/// Run `test` with the clock at the day a capture shows (30 June 2026), so a day's fact reads the
/// same on every run, not as "Overdue" once the day has gone by.
fn at_capture_day<T>(test: impl FnOnce() -> T) -> T {
    let at = tilo_ui_base::clock::capture_wall().expect("the capture day exists in the local zone");
    tilo_process_services::time::testing::with_wall(at, test)
}

fn node_named(harness: &ui::headless::Driver, name: &str) -> ui::accesskit::NodeId {
    harness.a11y_node_named(name).unwrap_or_else(|| {
        panic!(
            "{name:?} is drawn; the tree names {:?}",
            harness
                .a11y_nodes()
                .into_iter()
                .filter_map(|(_, node)| node.label().map(str::to_owned))
                .collect::<Vec<_>>()
        )
    })
}

/// A value set elsewhere reaches the control showing it, whatever the control is.
#[test]
fn a_bound_control_shows_the_value_the_app_bound() {
    at_capture_day(|| {
        let rich = |text: &str| {
            Value::Rich(wire::rich::RichText {
                blocks: vec![wire::rich::Block {
                    kind: "paragraph".to_owned(),
                    text: text.to_owned(),
                    ..wire::rich::Block::default()
                }],
                ..wire::rich::RichText::default()
            })
        };
        let labelled = [
            ("label", Value::text("Due")),
            ("optional", Value::Bool(true)),
        ];
        let shown = |kind: &str, props: &[(&str, Value)], value: Value, name: &str| {
            let (_app, harness) = drawn(&bound_page(kind, props, value));
            let target = node_named(&harness, name);
            harness
                .a11y_nodes()
                .into_iter()
                .find(|(id, _)| *id == target)
                .map(|(_, node)| node)
                .expect("the node is in the tree")
        };
        // What the field is for, and the day the app bound as the day's own fact ("Due, Today"),
        // never as the "Add date" a field that holds no day offers.
        let today = tilo_ui_base::clock::today();
        let bound = ui::widget::DateField::spoken(Some("Due"), Some(today), None);
        assert_ne!(
            bound,
            ui::widget::DateField::spoken(Some("Due"), None, None),
            "a day the app bound reads as a day"
        );
        let day = shown(
            "ui.DateField",
            &labelled,
            Value::some(Value::text(today.strftime("%Y-%m-%d").to_string())),
            &bound,
        );
        assert_eq!(
            day.label(),
            Some(bound.as_str()),
            "the day the app bound is the day the field says"
        );
        let boxed = shown(
            "ui.Checkbox",
            &[("label", Value::text("Done"))],
            Value::Bool(true),
            "Done",
        );
        assert_eq!(
            boxed.toggled(),
            Some(ui::accesskit::Toggled::True),
            "the mark the app sent is shown"
        );
        let toggle = shown(
            "ui.Toggle",
            &[("label", Value::text("Sync"))],
            Value::Bool(true),
            "Sync",
        );
        assert_eq!(
            toggle.toggled(),
            Some(ui::accesskit::Toggled::True),
            "the side the app sent is shown"
        );
        let input = shown(
            "ui.TextInput",
            &[("placeholder", Value::text("Title"))],
            Value::text("Q3 plan"),
            "Field",
        );
        assert_eq!(
            input.value(),
            Some("Q3 plan"),
            "the text the app sent is shown"
        );
        let written = shown("ui.RichInput", &[], rich("Q3 plan"), "Field");
        assert_eq!(
            written.value(),
            Some("Q3 plan"),
            "the rich text the app sent is shown"
        );
    });
}

/// A day picked in the calendar reaches the app as the value the field now holds, not as a splice
/// of the text it reads as. A field its app gives no label reads as the day it holds.
#[test]
fn a_picked_day_is_sent_as_the_day_the_field_now_holds() {
    at_capture_day(|| {
        let day = |day: &str| {
            ui::widget::DateField::spoken(
                Some("Due"),
                jiff::civil::Date::strptime("%Y-%m-%d", day).ok(),
                None,
            )
        };
        let (mut app, mut harness) = drawn(&bound_page(
            "ui.DateField",
            &[
                ("label", Value::text("Due")),
                ("optional", Value::Bool(true)),
            ],
            Value::some(Value::text("2026-06-30")),
        ));
        let field = node_named(&harness, &day("2026-06-30"));
        harness
            .perform_a11y_action(field, &tilo_ui_base::a11y::Action::Activate)
            .expect("the field opens its calendar");
        harness.relayout();
        let calendar = node_named(&harness, "Calendar");
        harness
            .perform_a11y_action(
                calendar,
                &tilo_ui_base::a11y::Action::SetValue("2026-07-01".to_owned()),
            )
            .expect("a day is picked");
        harness.relayout();
        drawn_window(&mut harness).flush();
        assert_eq!(
            told(&mut app),
            [ToApp::Edit {
                level: Level::Root,
                target: doc(),
                key: "field".to_owned(),
                text: "2026-07-01".to_owned(),
                taken_at: None,
            }],
            "a picked day is the value the field now holds"
        );
        let shown = harness
            .a11y_nodes()
            .into_iter()
            .find_map(|(_, node)| node.label().map(str::to_owned))
            .filter(|label| *label == day("2026-07-01"));
        assert_eq!(
            shown,
            Some(day("2026-07-01")),
            "the picked day is the day the field shows"
        );
        // A day the app sets after the field is drawn shows in place.
        send(
            &mut app,
            &[ToUi::Bound {
                level: Level::Root,
                key: "field".to_owned(),
                value: Value::some(Value::text("2026-07-05")),
                acked: 1,
            }],
        );
        drawn_window(&mut harness).receive();
        harness.relayout();
        let shown = harness
            .a11y_nodes()
            .into_iter()
            .find_map(|(_, node)| node.label().map(str::to_owned))
            .filter(|label| *label == day("2026-07-05"));
        assert_eq!(
            shown,
            Some(day("2026-07-05")),
            "a day the app set later shows in place"
        );
    });
}

/// A mark or a turn reaches the app as the state the control now holds.
#[test]
fn a_mark_or_a_turn_is_sent_as_the_state_the_control_now_holds() {
    let (mut app, mut harness) = drawn(&bound_page(
        "ui.Checkbox",
        &[("label", Value::text("Done"))],
        Value::Bool(false),
    ));
    let boxed = node_named(&harness, "Done");
    harness
        .perform_a11y_action(boxed, &tilo_ui_base::a11y::Action::Activate)
        .expect("the box is chosen");
    harness.relayout();
    drawn_window(&mut harness).flush();
    assert_eq!(
        told(&mut app),
        [ToApp::Toggle {
            level: Level::Root,
            target: doc(),
            key: "field".to_owned(),
            checked: true,
        }],
        "a chose marks the box"
    );

    let (mut app, mut harness) = drawn(&bound_page(
        "ui.Toggle",
        &[("label", Value::text("Sync"))],
        Value::Bool(false),
    ));
    let toggle = node_named(&harness, "Sync");
    harness
        .perform_a11y_action(toggle, &tilo_ui_base::a11y::Action::Activate)
        .expect("the switch turns");
    harness.relayout();
    drawn_window(&mut harness).flush();
    assert_eq!(
        told(&mut app),
        [ToApp::Toggle {
            level: Level::Root,
            target: doc(),
            key: "field".to_owned(),
            checked: true,
        }],
        "a turn switches it on"
    );
}

fn list_page() -> Vec<ToUi> {
    list_page_keyed("shell")
}

fn list_page_keyed(key: &str) -> Vec<ToUi> {
    let mut list = UiNode::empty("ui.VirtualList", "list");
    list.props.insert("in_column".to_owned(), Value::Bool(true));
    let mut docked = UiNode::empty("ui.Docked", "docked");
    docked.children.push(list);
    let mut overview = UiNode::empty("part", "overview");
    overview
        .props
        .insert("name".to_owned(), Value::text("overview"));
    overview.children.push(docked);
    let mut shell = UiNode::empty("ui.NavShell", key);
    shell.children.push(overview);
    vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: shell,
        front: None,
        capture_protected: false,
    }]
}

/// A shell built anew opens on the screen a new window opens on; the window remembers the column
/// the person is looking at, and hands it to the shell it builds.
#[test]
fn a_window_keeps_the_column_in_front_when_its_shell_is_built_anew() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    let front = |window: &mut AppWindow| window.shell_ref().map(NavShell::front_pane);
    send(&mut app, &list_page());
    window.receive();
    assert!(
        !window.shell_ref().expect("the shell").has_content(),
        "a list with nothing open lists for the whole window"
    );
    // The person taps a row: the window shows it in front of the list.
    send(&mut app, &opened_note("a", "Alpha"));
    window.receive();
    assert_eq!(front(&mut window), Some(NavPane::Content));
    // The app's views change key, so the shell is built anew.
    send(&mut app, &list_page_keyed("again"));
    window.receive();
    assert!(window.failed().is_none(), "{:?}", window.failed());
    assert_eq!(
        front(&mut window),
        Some(NavPane::Content),
        "the new shell shows the column the person is looking at, not the one a window opens on"
    );
    // Back closes the note: the list is alone again, and the app saying a row opened brings no
    // column forward until one is beside the list.
    send(
        &mut app,
        &[
            ToUi::Close,
            ToUi::Front {
                front: wire::Front::Input,
                shows: None,
            },
        ],
    );
    window.receive();
    assert!(window.failed().is_none(), "{:?}", window.failed());
    assert_eq!(front(&mut window), Some(NavPane::Overview));
}

/// A shell with a sidebar and the body `content`, as a notebook draws one.
fn chooser_shell(content: Vec<UiNode>) -> UiNode {
    let part = |name: &str, children: Vec<UiNode>| {
        let mut node = UiNode::empty(PART, &format!("shell#{name}"));
        node.props.insert("name".to_owned(), Value::text(name));
        node.children = children;
        node
    };
    let mut tree = UiNode::empty(&kind("EmptyState"), "shell#none");
    tree.props
        .insert("title".to_owned(), Value::text("No notes yet"));
    let mut shell = UiNode::empty(&kind("NavShell"), "shell");
    shell
        .props
        .insert("sidebar_title".to_owned(), Value::text("Notes"));
    let mut file = UiNode::empty(&kind("MenuButton"), "shell#file");
    file.props.insert("label".to_owned(), Value::text("File"));
    let mut new_note = UiNode::empty(&kind("Button"), "shell#new");
    new_note
        .props
        .insert("label".to_owned(), Value::text("New note"));
    new_note
        .props
        .insert("role".to_owned(), Value::text("primary"));
    new_note.events.insert(
        "press".to_owned(),
        crate::Event {
            invokes: Some(crate::Invocation {
                resource: "1".to_owned(),
                key: None,
                action: "new".to_owned(),
                press: None,
                whole: false,
            }),
            ..crate::Event::default()
        },
    );
    shell.children.push(part("sidebar_actions", vec![file]));
    shell.children.push(part("sidebar", vec![tree]));
    shell.children.push(part("content", content));
    shell.children.push(part("actions", vec![new_note]));
    shell
}

fn chooser_page(content: Vec<UiNode>) -> Vec<ToUi> {
    let mut target = doc();
    target.id = "1".to_owned();
    target.ty = "test.tasks".to_owned();
    vec![
        ToUi::Open {
            level: Level::Root,
            target,
            tree: chooser_shell(content),
            front: None,

            capture_protected: false,
        },
        ToUi::Actions(catalogue_of("New note", None)),
    ]
}

#[test]
fn new_file_puts_the_keyboard_in_code_past_the_name_and_read_only_preview() {
    let (mut app, mut harness) = drawn(&chooser_page(vec![]));
    drawn_window(&mut harness).act(UiEvent::Press("shell#new".to_owned()));
    drawn_window(&mut harness).flush();
    let _ = sent(&mut app);
    let field = |kind, key: &str| {
        let mut input = UiNode::empty(kind, key);
        input.binding = Some(crate::Binding {
            field: Some(("a/notes:a".to_owned(), key.to_owned())),
            kind: Some("notes.Note".to_owned()),
            name: key.to_owned(),
        });
        input
    };
    let mut preview = field("ui.CodeEditor", "preview");
    preview
        .props
        .insert("read_only".to_owned(), Value::Bool(true));
    let mut content = UiNode::empty("stack", "file");
    content.children = vec![
        field("ui.EditableLabel", "name"),
        preview,
        field("ui.CodeEditor", "source"),
    ];
    let mut page = chooser_page(vec![content]);
    for key in ["name", "preview", "source"] {
        page.push(ToUi::Bound {
            level: Level::Root,
            key: key.to_owned(),
            value: Value::text(if key == "name" { "untitled" } else { "" }),
            acked: 0,
        });
    }
    page.push(ToUi::Front {
        front: wire::Front::Input,
        shows: Some((1, note("a"))),
    });
    send(&mut app, &page);
    answer_presses(&mut app, &mut harness);
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("source")
    );
    harness.type_text("fn");
    drawn_window(&mut harness).flush();
    let heard = sent(&mut app);
    let mut code = String::new();
    for (key, insert) in typed_words(&heard) {
        assert_eq!(key, "source");
        code.push_str(&insert);
    }
    assert_eq!(code, "fn", "{heard:?}");
}

#[test]
fn clicking_the_reused_title_during_new_keeps_one_word_on_one_page() {
    let mut input = UiNode::empty("ui.TextInput", "title");
    input.binding = Some(crate::Binding {
        field: Some(("a/notes:a".to_owned(), "title".to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: "Title".to_owned(),
    });
    let title = |text: &str| ToUi::Bound {
        level: Level::Root,
        key: "title".to_owned(),
        value: Value::text(text),
        acked: 0,
    };
    let mut page = chooser_page(vec![input]);
    page.push(title(""));
    page.push(ToUi::Front {
        front: wire::Front::Action,
        shows: Some((0, note("a"))),
    });
    let (mut app, mut harness) = drawn(&page);
    drawn_window(&mut harness).act(UiEvent::Press("shell#new".to_owned()));
    drawn_window(&mut harness).flush();
    harness.click_named("title").expect("the reused title");
    harness.type_text("Trip to Lisb");
    drawn_window(&mut harness).flush();
    assert!(typed_words(&sent(&mut app)).is_empty());
    send(
        &mut app,
        &[
            ToUi::Front {
                front: wire::Front::Input,
                shows: Some((1, note("b"))),
            },
            title(""),
        ],
    );
    answer_presses(&mut app, &mut harness);
    harness.type_text("on");
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    let messages = sent(&mut app);
    let mut title = String::new();
    for message in &messages {
        if let ToApp::Splice { target, insert, .. } = message {
            assert_eq!(*target, note("b"));
            title.push_str(insert);
        }
    }
    assert_eq!(title, "Trip to Lisbon", "{messages:?}");
}

#[test]
fn an_agent_opening_another_page_before_the_receipt_keeps_the_typed_title_on_its_note() {
    let (mut app, mut window) = window();
    let mut input = UiNode::empty("ui.TextInput", "title");
    input.binding = Some(crate::Binding {
        field: Some(("a/notes:a".to_owned(), "title".to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: "Title".to_owned(),
    });
    let title = |text: &str| ToUi::Bound {
        level: Level::Root,
        key: "title".to_owned(),
        value: Value::text(text),
        acked: 0,
    };
    let mut page = chooser_page(vec![input]);
    page.push(title(""));
    send(&mut app, &page);
    window.receive();
    window.act(UiEvent::Press("shell#new".to_owned()));
    window.act(UiEvent::Edit(
        "title".to_owned(),
        "Trip to Lisbon".to_owned(),
    ));
    window.flush();
    assert!(
        sent(&mut app)
            .iter()
            .all(|m| !matches!(m, ToApp::Splice { .. }))
    );
    send(
        &mut app,
        &[
            ToUi::Front {
                front: wire::Front::Input,
                shows: Some((1, note("a"))),
            },
            title(""),
            ToUi::Front {
                front: wire::Front::Action,
                shows: Some((0, note("b"))),
            },
            title("Groceries"),
            ToUi::Took { fired: 1 },
        ],
    );
    window.receive();
    window.flush();
    let sent = sent(&mut app);
    assert!(
        matches!(&sent[..], [ToApp::Splice { target, shown, insert, .. }]
        if *target == note("a") && shown.is_empty() && insert == "Trip to Lisbon"),
        "{sent:?}"
    );
    assert_eq!(window.bound_value("title"), Some(Value::text("Groceries")));
}

#[test]
fn the_first_note_starts_from_the_empty_body_even_when_copied_into_the_list() {
    let mut state = UiNode::empty("ui.EmptyState", "start");
    state
        .props
        .insert("title".into(), Value::text("Start your first note"));
    let mut page = chooser_page(vec![state]);
    let ToUi::Open { tree, .. } = &mut page[0] else {
        panic!("the notebook opens");
    };
    tree.children
        .iter_mut()
        .find(|part| part.key == "shell#sidebar")
        .unwrap()
        .children
        .clear();
    let (mut app, mut harness) = drawn(&page);
    for size in [(390, 844), (1280, 800)] {
        harness.relayout_at(size).unwrap();
        harness.relayout();
        let _ = sent(&mut app);
        let action = named_node(&harness, "New note");
        harness
            .perform_a11y_action(action, &tilo_ui_base::a11y::Action::Activate)
            .unwrap();
        drawn_window(&mut harness).flush();
        let messages = sent(&mut app);
        assert!(
            messages.iter().any(|message| match message {
                ToApp::Invoke { address, .. } => address.action == "new",
                ToApp::Fire { key, event, .. } => key == "shell#new" && event == "press",
                _ => false,
            }),
            "{size:?}: {messages:?}"
        );
    }
}

#[test]
fn a_phone_tree_can_create_another_item_without_opening_one_first() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut page = chooser_page(vec![UiNode::empty(&kind("EmptyState"), "unopened")]);
    let tree = page
        .iter_mut()
        .find_map(|message| match message {
            ToUi::Open { tree, .. } => Some(tree),
            _ => None,
        })
        .expect("the notebook opens");
    let sidebar = tree
        .children
        .iter_mut()
        .find(|part| part.key == "shell#sidebar")
        .unwrap();
    let mut notes = UiNode::empty(&kind("TreeView"), "notes");
    notes
        .props
        .insert("name".to_owned(), Value::text("My notebook"));
    sidebar.children = vec![notes];
    send(&mut app, &page);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (390, 844));
    harness.present_in_window_bar();
    harness.relayout();
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).shell_ref().unwrap().front_pane(),
        NavPane::Sidebar
    );
    let action = named_node(&harness, "New note");
    harness
        .perform_a11y_action(action, &tilo_ui_base::a11y::Action::Activate)
        .unwrap();
    drawn_window(&mut harness).flush();
    let messages = sent(&mut app);
    assert!(
        messages.iter().any(|message| match message {
            ToApp::Invoke { address, .. } => address.action == "new",
            ToApp::Fire { key, event, .. } => key == "shell#new" && event == "press",
            _ => false,
        }),
        "{messages:?}"
    );
    harness.relayout_at((1280, 800)).unwrap();
    harness.relayout();
    let built = drawn_window(&mut harness).composed().unwrap();
    assert_eq!(
        crate::shell::part_children(built, "sidebar_actions").len(),
        1
    );
    assert_eq!(crate::shell::part_children(built, "actions").len(), 1);
}

/// A one-column window has room for one screen. Where the body holds only an empty state (nothing
/// chosen or open), the screen is the sidebar, where the person chooses; the empty body is no
/// screen to open on.
#[test]
fn a_one_column_window_whose_body_holds_only_an_empty_state_opens_on_its_sidebar() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut nothing = UiNode::empty(&kind("EmptyState"), "shell#unopened");
    nothing
        .props
        .insert("title".to_owned(), Value::text("Nothing open"));
    send(&mut app, &chooser_page(vec![nothing.clone()]));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (390, 844));
    harness.present_in_window_bar();
    harness.relayout();
    harness.relayout();
    {
        let window = drawn_window(&mut harness);
        let shell = window.shell_ref().expect("the shell");
        assert_eq!(
            shell.geometry().sidebar,
            SidebarPlacement::Screen,
            "a phone shows one column at a time"
        );
        assert_eq!(
            shell.front_pane(),
            NavPane::Sidebar,
            "the window opens on the sidebar, which chooses, not on a body with nothing in it"
        );
    }
    // The list's state carries the action, so the line naming what the control starts stands
    // under its words, where the state does.
    {
        let state = state_in(
            drawn_window(&mut harness).composed().expect("the window"),
            "sidebar",
        );
        assert_eq!(
            state.props.get("action"),
            Some(&Value::text("New note")),
            "the sidebar's state offers the primary action"
        );
        assert_eq!(
            state.props.get("message"),
            Some(&Value::text(crate::i18n::t("tilolang-empty-start-here"))),
            "the line under it says what that control starts"
        );
    }
    // The state says what to do: it offers the app's primary action, and pressing it runs it.
    let action = named_node(&harness, "New note");
    harness
        .perform_a11y_action(action, &tilo_ui_base::a11y::Action::Activate)
        .expect("the state's action presses");
    drawn_window(&mut harness).flush();
    // It is the bar's control the view declared, pressed: the app runs the action on what the
    // view gave it there, not an event of a state its view never drew.
    let sent = sent(&mut app);
    assert!(
        sent.iter().any(|message| match message {
            ToApp::Invoke { address, .. } => address.action == "new",
            ToApp::Fire { key, event, .. } => key == "shell#new" && event == "press",
            _ => false,
        }),
        "the state's action presses the bar's New note: {sent:?}"
    );
    // A place chosen in the sidebar shows its page in front: the window does not take the person
    // back to the sidebar over a body that has something in it.
    let mut page = UiNode::empty(&kind("Text"), "shell#note");
    page.props.insert("value".to_owned(), Value::text("A note"));
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Root,
            target: {
                let mut target = doc();
                target.id = "1".to_owned();
                target.ty = "test.tasks".to_owned();
                target
            },
            tree: chooser_shell(vec![page]),
            front: Some(wire::Front::Input),

            capture_protected: false,
        }],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness)
            .shell_ref()
            .expect("the shell")
            .front_pane(),
        NavPane::Content,
        "a body that shows something stays in front of the sidebar"
    );
}

/// A width that stands both columns beside each other needs no choice, and makes none: each
/// state keeps its words, and only the body's offers the bar's action, which has no control in
/// the sidebar's row.
#[test]
fn a_docked_window_leaves_its_empty_states_their_words_alone() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut nothing = UiNode::empty(&kind("EmptyState"), "shell#unopened");
    nothing
        .props
        .insert("title".to_owned(), Value::text("Nothing open"));
    send(&mut app, &chooser_page(vec![nothing]));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.present_in_window_bar();
    harness.relayout();
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness)
            .shell_ref()
            .expect("the shell")
            .geometry()
            .sidebar,
        SidebarPlacement::Docked,
        "both columns stand beside each other, so no screen is chosen"
    );
    // The bar's control stands beside the list, so the list's state keeps its words alone: a
    // "start one here" there would point at nothing. The body's state, with no bar control of
    // its own row, offers the action.
    let composed = drawn_window(&mut harness).composed().expect("the window");
    let sidebar = state_in(composed, "sidebar");
    assert!(
        !sidebar.props.contains_key("action") && !sidebar.props.contains_key("message"),
        "the docked sidebar's state names no action and points at none: {sidebar:?}"
    );
    assert_eq!(
        state_in(composed, "content").props.get("action"),
        Some(&Value::text("New note")),
        "the body's state offers the primary action"
    );
}

/// The empty state `column` holds in `tree`, where it holds one.
fn state_in(tree: &UiNode, column: &str) -> UiNode {
    fn find(node: &UiNode) -> Option<UiNode> {
        if node.kind == kind("EmptyState") {
            return Some(node.clone());
        }
        node.children.iter().find_map(find)
    }
    crate::shell::part_children(tree, column)
        .iter()
        .find_map(find)
        .unwrap_or_else(|| panic!("{column} holds an empty state: {tree:?}"))
}

fn overview_list(window: &mut AppWindow) -> &mut ui::widget::DescribedList {
    window
        .shell_mut()
        .and_then(|shell| shell.overview_list_mut())
        .expect("the overview's list")
}

#[test]
fn the_row_of_the_view_beside_the_list_is_selected_once_the_rows_arrive() {
    let (mut app, mut window) = window();
    send(&mut app, &list_page());
    // The view beside the list opens before the app has rendered any of the list's rows: the list
    // cannot name the row of the view it shows until they come.
    send(&mut app, &opened_note("a", "Alpha"));
    window.receive();
    assert!(
        window.failed().is_none(),
        "the views were taken: {:?}",
        window.failed()
    );
    send(
        &mut app,
        &[ToUi::Rows {
            level: Level::Root,
            list: "list".to_owned(),
            len: 2,
            start: 0,
            keys: vec!["notes/a".to_owned(), "notes/b".to_owned()],
            rows: vec![
                UiNode::empty("ui.ListItem", "notes/a"),
                UiNode::empty("ui.ListItem", "notes/b"),
            ],
        }],
    );
    window.receive();
    assert!(
        window.failed().is_none(),
        "the rows were taken: {:?}",
        window.failed()
    );
    let list = overview_list(&mut window)
        .list()
        .expect("the overview's list");
    let selection = list.selection();
    assert!(
        selection.is_selected(&"notes/a".to_owned()),
        "the row of the view shown is the selected one"
    );
    assert!(!selection.is_selected(&"notes/b".to_owned()), "only it is");
}

/// A list whose own view chooses a row — the item its window's content column holds open — keeps
/// that choice while no view stands beside the list: the window chooses for the list only the row
/// of a view it shows after it.
#[test]
fn a_lists_own_choice_stands_while_no_view_shows_beside_it() {
    let (mut app, mut window) = window();
    let mut page = list_page();
    if let Some(ToUi::Open { tree, .. }) = page.first_mut() {
        let list = &mut tree.children[0].children[0].children[0];
        list.props.insert(
            "chosen".to_owned(),
            Value::List(vec![Value::Ref(note("b"))]),
        );
    }
    send(&mut app, &page);
    send(
        &mut app,
        &[ToUi::Rows {
            level: Level::Root,
            list: "list".to_owned(),
            len: 2,
            start: 0,
            keys: vec!["notes/a".to_owned(), "notes/b".to_owned()],
            rows: vec![
                UiNode::empty("ui.ListItem", "notes/a"),
                UiNode::empty("ui.ListItem", "notes/b"),
            ],
        }],
    );
    window.receive();
    assert!(
        window.failed().is_none(),
        "the list and its rows were taken: {:?}",
        window.failed()
    );
    // The list is laid out and synced as a window shows it: the rows it held its choice for
    // answer for it.
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.relayout();
    harness.relayout();
    let selection = overview_list(drawn_window(&mut harness))
        .list()
        .expect("the overview's list")
        .selection();
    assert!(
        selection.is_selected(&"notes/b".to_owned()),
        "the row the list's view chose stands chosen"
    );
    assert!(
        !selection.is_selected(&"notes/a".to_owned()),
        "only it does"
    );
}

fn shell_node(key: &str, props: &[(&str, Value)], parts: Vec<(&str, Vec<UiNode>)>) -> UiNode {
    let mut shell = UiNode::empty(&kind("NavShell"), key);
    for (name, value) in props {
        shell.props.insert((*name).to_owned(), value.clone());
    }
    for (name, children) in parts {
        let mut part = UiNode::empty(PART, &format!("{key}#{name}"));
        part.props.insert("name".to_owned(), Value::text(name));
        part.children = children;
        shell.children.push(part);
    }
    shell
}

fn header_button(key: &str, label: &str, role: &str) -> UiNode {
    let mut button = UiNode::empty(&kind("Button"), key);
    button.props.insert("label".to_owned(), Value::text(label));
    if !role.is_empty() {
        button
            .props
            .insert("role".to_owned(), Value::some(Value::text(role)));
    }
    button
        .events
        .insert("press".to_owned(), wire::Event::default());
    button
}

fn list_node(key: &str) -> UiNode {
    UiNode::empty(&kind("VirtualList"), key)
}

fn bounds_named(harness: &ui::headless::Driver, name: &str) -> ui::kurbo::Rect {
    harness
        .a11y_nodes()
        .into_iter()
        .find_map(|(_, node)| {
            (node.label() == Some(name))
                .then(|| {
                    node.bounds()
                        .map(|b| ui::kurbo::Rect::new(b.x0, b.y0, b.x1, b.y1))
                })
                .flatten()
        })
        .unwrap_or_else(|| {
            let drawn: Vec<String> = harness
                .a11y_nodes()
                .into_iter()
                .filter_map(|(_, node)| node.label().map(str::to_owned))
                .collect();
            panic!("{name:?} is drawn: {drawn:?}")
        })
}

/// The window after the root's that draws a list of its own moves the window there: its list's
/// actions are in the window's one bar from the frame that shows them, where a person presses them,
/// and the list's title is the window's.
#[test]
fn the_list_a_window_moves_to_brings_its_actions_placed_into_the_one_bar() {
    let root = shell_node(
        "shell",
        &[("overview_title", Value::text("Inbox"))],
        vec![
            ("overview", vec![list_node("inbox")]),
            (
                "overview_actions",
                vec![
                    header_button("new-task", "New task", "primary"),
                    header_button("new-project", "New project", ""),
                ],
            ),
            ("content", vec![UiNode::empty("stack", "none")]),
        ],
    );
    let (mut app, mut harness) = drawn(&[ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: root,
        front: None,
        capture_protected: false,
    }]);
    assert!(
        drawn_window(&mut harness).failed().is_none(),
        "the window opened: {:?}",
        drawn_window(&mut harness).failed()
    );
    assert!(
        bounds_named(&harness, "New task").width() > 0.0,
        "the window's own primary stands in its bar"
    );
    // The app opens a project beside the list: its view draws a list of its own.
    let project = shell_node(
        "project",
        &[("overview_title", Value::text("Move flat"))],
        vec![
            ("overview", vec![list_node("tasks")]),
            (
                "overview_actions",
                vec![
                    header_button("add", "Add task", "primary"),
                    header_button("section", "New section", ""),
                ],
            ),
            ("content", vec![UiNode::empty("stack", "none")]),
        ],
    );
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Detail,
            target: note("p"),
            tree: project,
            front: None,

            capture_protected: false,
        }],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    let added = bounds_named(&harness, "Add task");
    assert!(
        added.width() > 0.0 && added.y0 < 56.0,
        "the project's primary stands in the window's bar, placed: {added:?}"
    );
    let section = bounds_named(&harness, "New section");
    assert!(
        section.width() > 0.0 && section.y0 < 56.0,
        "the project's other action stands in the bar, placed: {section:?}"
    );
}
fn node_of<'a>(tree: &'a mut UiNode, kind: &str) -> Option<&'a mut UiNode> {
    if tree.kind == kind {
        return Some(tree);
    }
    tree.children
        .iter_mut()
        .find_map(|child| node_of(child, kind))
}

fn listed_rows(items: &[(&str, &str)]) -> Vec<ToUi> {
    let mut keys = Vec::new();
    let mut rows = Vec::new();
    for (id, title) in items {
        let mut row = UiNode::empty(&kind("ListRow"), &format!("rows/{id}#row"));
        row.props.insert("title".to_owned(), Value::text(*title));
        let mut item = UiNode::empty(&kind("ListItem"), &format!("rows/{id}"));
        item.props.insert(
            "item".to_owned(),
            Value::Ref(ResourceRef {
                id: (*id).to_owned(),
                ty: "tasks.Task".to_owned(),
            }),
        );
        item.children.push(row);
        keys.push(format!("rows/{id}"));
        rows.push(item);
    }
    vec![ToUi::Rows {
        level: Level::Root,
        list: "list".to_owned(),
        len: u32::try_from(keys.len()).expect("a few rows"),
        start: 0,
        keys,
        rows,
    }]
}

/// A list waiting on the rows it asked its app for draws no frame while they have not come; their
/// arrival asks for the frame that shows them, and the list is still again once it has.
#[test]
fn a_list_waiting_on_its_rows_draws_no_frame_until_they_come() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut app, mut window) = window();
    let mut list = list_node("list");
    list.props.insert("fill".to_owned(), Value::Float(1.0));
    let mut page = UiNode::empty("stack", "page");
    page.children = vec![list];
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: page,
            front: None,
            capture_protected: false,
        }],
    );
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (800, 600));
    harness.idle();
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Rows { .. })),
        "the list asks its app for the rows it shows"
    );
    harness.idle();
    assert!(
        !harness.frame_owed(),
        "a list waiting on rows that have not come owes no frame"
    );

    send(&mut app, &listed_rows(&[("a", "Alpha"), ("b", "Beta")]));
    drawn_window(&mut harness).receive();
    assert!(
        harness.frame_owed(),
        "the rows arriving ask for the frame that shows them"
    );
    let drawn = harness.frames();
    harness.idle();
    assert!(harness.frames() > drawn, "the rows are drawn");
    // What the frame that showed them owes the app goes, as a window's host sends it.
    drawn_window(&mut harness).flush();
    harness.idle();
    assert!(!harness.frame_owed(), "once shown, the list owes no frame");
    assert!(
        bounds_named(&harness, "Alpha").height() > 0.0,
        "the row that came is shown"
    );
}

/// A call inside a list's row is a boundary of its own: the app names it, and the window measures
/// the slot the list gave the row.
#[test]
fn a_row_that_reads_its_space_is_told_the_slot_the_list_gave_it() {
    let (mut app, mut window) = window();
    let mut list = list_node("list");
    list.props.insert("fill".to_owned(), Value::Float(1.0));
    let mut page = UiNode::empty("stack", "page");
    page.children = vec![list];
    let row = |key: &str| {
        let mut body = UiNode::empty("stack", &format!("{key}~body"));
        let mut said = UiNode::empty("ui.Text", &format!("{key}~line"));
        said.props.insert("value".to_owned(), Value::text("a page"));
        body.children = vec![said];
        // The second item uses the list's native row. Its call and
        // component have different keys from the mounted swipe row.
        let mut call = if key == "rows/b" {
            body = UiNode::empty(&kind("ListRow"), "person");
            body.props.insert("title".to_owned(), Value::text("Ada"));
            view_call("contact", 1)
        } else {
            view_call(key, 1)
        };
        call.children = vec![body];
        let mut item = UiNode::empty(&kind("ListItem"), key);
        item.props.insert(
            "item".to_owned(),
            Value::Ref(ResourceRef {
                id: key.to_owned(),
                ty: "tasks.Task".to_owned(),
            }),
        );
        item.children = vec![call];
        item
    };
    send(
        &mut app,
        &[
            ToUi::Open {
                level: Level::Root,
                target: doc(),
                tree: page,
                front: None,
                capture_protected: false,
            },
            ToUi::Spaces {
                level: Level::Root,
                keys: vec!["rows/a".to_owned(), "contact".to_owned()],
            },
        ],
    );
    window.receive();
    // The list's rows are the app's answer once the window has asked for them.
    send(
        &mut app,
        &[ToUi::Rows {
            level: Level::Root,
            list: "list".to_owned(),
            len: 2,
            start: 0,
            keys: vec!["rows/a".to_owned(), "rows/b".to_owned()],
            rows: vec![row("rows/a"), row("rows/b")],
        }],
    );
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (800, 600));
    window_of(&mut harness).flush();
    let rem = f64::from(ui::widget::arrange::rem_of(harness.theme()));
    let failure = window_of(&mut harness).failed();
    assert!(failure.is_none(), "the window took the page: {failure:?}");
    let told = spaces(&mut app);
    for key in ["rows/a", "contact"] {
        let found = told
            .iter()
            .find(|(_, told, _, _)| told == key)
            .unwrap_or_else(|| panic!("{key} is told the slot it has: {told:?}"));
        assert!(
            f64::from(found.2) * rem > 100.0,
            "{key} stands in the list's width: {found:?} at {rem} px"
        );
        assert!(
            f64::from(found.3) > 0.0,
            "{key} has the room its row takes: {found:?}"
        );
    }
    harness.resize((360, 600)).expect("narrow list");
    window_of(&mut harness).flush();
    let narrow = spaces(&mut app);
    let width = narrow
        .iter()
        .find(|(_, key, _, _)| key == "contact")
        .unwrap_or_else(|| panic!("contact follows the list: {narrow:?}"))
        .2;
    assert!((250.0..=360.5).contains(&(f64::from(width) * rem)));
}

/// A row that is a view of several parts (a person's row, then a line under it) shows each of them,
/// read as the row's own.
#[test]
fn a_row_of_several_views_shows_each_of_them() {
    let (mut app, mut window) = window();
    let mut list = list_node("list");
    list.props.insert("fill".to_owned(), Value::Float(1.0));
    let mut page = UiNode::empty("stack", "page");
    page.children = vec![list];
    let row = |key: &str, name: &str| {
        let mut listed = UiNode::empty(&kind("ListRow"), &format!("{key}~row"));
        listed.props.insert("title".to_owned(), Value::text(name));
        let mut said = UiNode::empty(&kind("Text"), &format!("{key}~line"));
        said.props
            .insert("value".to_owned(), Value::text("Keeps their place private"));
        let mut under = UiNode::empty("fragment", &format!("{key}~under"));
        under.children = vec![said];
        let mut call = UiNode::empty("fragment", &format!("{key}~call"));
        call.children = vec![listed, under];
        let mut item = UiNode::empty(&kind("ListItem"), key);
        item.props.insert("value".to_owned(), Value::text(key));
        item.children = vec![call];
        item
    };
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: page,
            front: None,
            capture_protected: false,
        }],
    );
    window.receive();
    send(
        &mut app,
        &[ToUi::Rows {
            level: Level::Root,
            list: "list".to_owned(),
            len: 2,
            start: 0,
            keys: vec!["rows/a".to_owned(), "rows/b".to_owned()],
            rows: vec![row("rows/a", "Ada"), row("rows/b", "Bruno")],
        }],
    );
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (800, 600));
    window_of(&mut harness).flush();
    for _ in 0..3 {
        harness.relayout();
    }
    let labels: Vec<String> = harness
        .a11y_nodes()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect();
    assert!(
        window_of(&mut harness).failed().is_none(),
        "the window took the page: {:?}",
        window_of(&mut harness).failed()
    );
    for name in ["Ada", "Bruno"] {
        assert!(
            labels.iter().any(|label| label == name),
            "each row is named by the person it lists: {labels:?}"
        );
    }
    assert_eq!(
        labels
            .iter()
            .filter(|label| *label == "Keeps their place private")
            .count(),
        2,
        "the line under each row is read with it: {labels:?}"
    );
}

/// A window whose own list shows an item as its page is named by the item, as its row names it (a
/// task opened from search reads "Pay rent" in the desktop's tab), and by its page again once the
/// list shows none.
#[test]
fn a_window_showing_an_item_as_its_page_is_named_by_the_item() {
    let (mut app, mut window) = window();
    let page = list_page();
    let Some(ToUi::Open { tree, .. }) = page.first() else {
        panic!("the page opens the window");
    };
    let mut opened = tree.clone();
    send(&mut app, &page);
    window.receive();
    send(
        &mut app,
        &listed_rows(&[
            ("root/tasks:t1", "Call the landlord"),
            ("root/tasks:t2", "Pay rent"),
        ]),
    );
    window.receive();
    let unopened = window.title().map(str::to_owned);
    assert_ne!(unopened.as_deref(), Some("Pay rent"));
    node_of(&mut opened, &kind("VirtualList"))
        .expect("the page's list")
        .props
        .insert(
            "open".to_owned(),
            Value::Ref(ResourceRef {
                id: "root/tasks:t2".to_owned(),
                ty: "tasks.Task".to_owned(),
            }),
        );
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: opened,
            front: None,

            capture_protected: false,
        }],
    );
    window.receive();
    send(
        &mut app,
        &listed_rows(&[
            ("root/tasks:t1", "Call the landlord"),
            ("root/tasks:t2", "Pay rent"),
        ]),
    );
    window.receive();
    assert!(window.failed().is_none(), "{:?}", window.failed());
    assert_eq!(
        window.title(),
        Some("Pay rent"),
        "named by the item it shows"
    );
    send(&mut app, &page);
    window.receive();
    assert_eq!(
        window.title().map(str::to_owned),
        unopened,
        "named by its page again"
    );
}

/// A choice of several rows is the person's own while it holds: the rows the app sends again after
/// a press leave it as it is, and only the window's own putting away of the choice ends it.
#[test]
fn a_choice_of_several_rows_outlasts_the_rows_the_app_sends_again() {
    use ui::widget::ListModel;
    let (mut app, mut window) = window();
    let mut page = list_page();
    let Some(ToUi::Open { tree, .. }) = page.first_mut() else {
        panic!("the page opens the window");
    };
    node_of(tree, &kind("VirtualList"))
        .expect("the page's list")
        .props
        .insert("multi_select".to_owned(), Value::Bool(true));
    send(&mut app, &page);
    window.receive();
    let items = [
        ("root/tasks:t1", "Call the landlord"),
        ("root/tasks:t2", "Pay rent"),
    ];
    send(&mut app, &listed_rows(&items));
    window.receive();
    assert!(
        window.failed().is_none(),
        "the rows were taken: {:?}",
        window.failed()
    );
    let list = overview_list(&mut window)
        .list_mut()
        .expect("the overview's list");
    let (first, second) = (
        "rows/root/tasks:t1".to_owned(),
        "rows/root/tasks:t2".to_owned(),
    );
    assert!(
        list.model().index_of(&first).is_some() && list.model().index_of(&second).is_some(),
        "the list holds the rows the app sent"
    );
    let mut chosen = list.selection();
    chosen.select_only(first.clone());
    chosen.toggle(second.clone());
    list.set_selection(chosen);
    assert_eq!(
        list.selection().len(list.model().len()),
        2,
        "both rows are chosen"
    );

    // The app sends its rows again, as it does after every press: the choice stays.
    send(&mut app, &listed_rows(&items));
    window.receive();
    let list = overview_list(&mut window)
        .list()
        .expect("the overview's list");
    let mut kept: Vec<String> = list.selection().stored_keys().cloned().collect();
    kept.sort();
    let mut want = vec![first, second];
    want.sort();
    assert_eq!(
        kept, want,
        "the choice of several rows outlasts the rows the app sends again"
    );

    // What the window kept of the choice gone — an action over the rows ran — the list puts its own
    // away with it.
    send(
        &mut app,
        &[ToUi::Patch {
            level: Level::Root,
            patches: vec![wire::Patch::SetProp {
                path: vec![
                    "overview".to_owned(),
                    "docked".to_owned(),
                    "list".to_owned(),
                ],
                name: "chosen".to_owned(),
                value: Some(Value::List(Vec::new())),
            }],
        }],
    );
    window.receive();
    assert!(
        window.failed().is_none(),
        "the choice was put away: {:?}",
        window.failed()
    );
    assert_eq!(
        overview_list(&mut window)
            .list()
            .expect("the overview's list")
            .selection()
            .len(2),
        0,
        "the choice the window put away is put away in the list"
    );
}

fn choose_several_page() -> Vec<ToUi> {
    let mut page = list_page();
    if let Some(ToUi::Open { tree, .. }) = page.first_mut() {
        let list = node_of(tree, &kind("VirtualList")).expect("the page's list");
        list.props
            .insert("multi_select".to_owned(), Value::Bool(true));
        list.events
            .insert("selected".to_owned(), wire::Event::default());
    }
    page
}

fn choices(app: &mut local::End) -> Vec<Option<Value>> {
    sent(app)
        .into_iter()
        .filter_map(|message| match message {
            ToApp::Fire { event, value, .. } if event == "selected" => Some(value),
            _ => None,
        })
        .collect()
}

fn chosen_rows(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::List(items)) => items
            .iter()
            .map(|item| match item {
                Value::Ref(reference) => reference.id.clone(),
                other => panic!("a chosen row is a reference, not {other:?}"),
            })
            .collect(),
        other => panic!("a choice is a list of rows, not {other:?}"),
    }
}

fn centre_of(harness: &mut ui::headless::Driver, key: &str) -> Option<(f64, f64)> {
    let centre = drawn_window(harness)
        .shell_mut()
        .and_then(|shell| shell.overview_list_mut())
        .and_then(|list| list.list())
        .and_then(|list| list.row_rect(&key.to_owned()))?
        .center();
    Some((centre.x, centre.y))
}

/// A row clicked plainly, another added with Control held, then Shift and the arrow: the walk
/// extends the choice the person gathered and the window reports it, so the bar for the choice
/// grows with it.
#[test]
fn a_ctrl_click_then_shift_down_extends_the_choice() {
    let (mut app, mut window) = window();
    send(&mut app, &choose_several_page());
    window.receive();
    let items = [
        ("root/tasks:t1", "Call the landlord"),
        ("root/tasks:t2", "Pay rent"),
        ("root/tasks:t3", "Plan the trip"),
    ];
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    // The window asks its app for the rows it shows, as it does over a socket: the app reads the
    // list's children anew (`RowsChanged` with a `Reset`), then renders the rows.
    for _ in 0..8 {
        harness.recompose().expect("a frame");
        drawn_window(&mut harness).flush();
        if !answer_rows(&mut app, &items) {
            continue;
        }
        drawn_window(&mut harness).receive();
        harness.recompose().expect("a frame");
        if centre_of(&mut harness, "rows/root/tasks:t1").is_some() {
            break;
        }
    }

    let (first, second, third) = (
        "rows/root/tasks:t1",
        "rows/root/tasks:t2",
        "rows/root/tasks:t3",
    );
    // A plain click puts the keyboard in the window and chooses the row it lands on.
    let (x, y) = centre_of(&mut harness, first).expect("the first row is laid out");
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    let choice = choices(&mut app).pop().expect("the click reports");
    assert_eq!(
        chosen_rows(choice.as_ref()),
        ["root/tasks:t1"],
        "the click begins the choice at its row"
    );
    // Control held for the next press, as the person holds it, adds the row it lands on.
    let (x, y) = centre_of(&mut harness, second).expect("the second row is laid out");
    harness.set_modifiers(&["ctrl".to_owned()]);
    harness.click_at(x, y);
    harness.set_modifiers(&[]);
    drawn_window(&mut harness).flush();
    let choice = choices(&mut app).pop().expect("the modified click reports");
    assert_eq!(
        chosen_rows(choice.as_ref()),
        ["root/tasks:t1", "root/tasks:t2"],
        "the modified click adds to the choice"
    );
    answer_presses(&mut app, &mut harness);
    // Shift and the arrow below: the walk extends the choice the person gathered.
    press(&mut harness, &["shift"], "ArrowDown");
    let named = |key: &str| key.trim_start_matches("rows/").to_owned();
    let choice = choices(&mut app).pop().expect("the walk reports");
    assert_eq!(
        chosen_rows(choice.as_ref()),
        [named(first), named(second), named(third)],
        "the walk extends the choice instead of replacing it"
    );
}

fn answer_rows(app: &mut local::End, items: &[(&str, &str)]) -> bool {
    let mut asked = false;
    for message in sent(app) {
        if matches!(message, ToApp::Rows { .. }) {
            asked = true;
        }
    }
    if asked {
        send(
            app,
            &[ToUi::RowsChanged {
                level: Level::Root,
                list: "list".to_owned(),
                len: u32::try_from(items.len()).expect("a few rows"),
                changes: vec![wire::RowChange::Reset],
            }],
        );
        send(app, &listed_rows(items));
    }
    asked
}

/// A change handler can still be working on the previous key when the next key and frame arrive.
/// The person and the handler must both see every character through the final submit.
#[test]
fn a_bound_field_keeps_every_key_while_its_change_handler_is_busy() {
    let mut page = bound_page("ui.TextInput", &[], Value::text(""));
    if let Some(ToUi::Open { tree, .. }) = page.first_mut() {
        let field = &mut tree.children[0];
        field.binding = Some(crate::Binding {
            field: None,
            kind: None,
            name: "Draft".to_owned(),
        });
        for event in ["changed", "submit"] {
            field
                .events
                .insert(event.to_owned(), wire::Event::default());
        }
    }
    let (mut app, mut harness) = drawn(&page);
    harness.click_named("field").unwrap();
    harness.relayout();
    // Several frames go by before the app replies to even the first change.
    for (key, expected) in [("1", "1"), ("2", "12"), ("7", "127")] {
        harness.key(key);
        drawn_window(&mut harness).flush();
        harness.relayout();
        assert_eq!(field_text(&harness, "Draft"), expected);
    }
    type_without_a_frame(&mut harness, "draft");
    drawn_window(&mut harness).flush();
    send(
        &mut app,
        &[ToUi::Bound {
            level: Level::Root,
            key: "field".to_owned(),
            value: Value::text("1"),
            acked: 1,
        }],
    );
    answer_presses(&mut app, &mut harness);
    harness.relayout();
    assert_eq!(field_text(&harness, "Draft"), "127draft");
    harness.key("Enter");
    drawn_window(&mut harness).flush();
    let mut text = String::new();
    let mut submitted = None;
    for message in sent(&mut app) {
        match message {
            ToApp::Splice { shown, insert, .. } => {
                assert_eq!(shown, text, "the field appended to the previous edit");
                text.push_str(&insert);
            }
            ToApp::Fire { event, value, .. } if event == "changed" => {
                assert_eq!(value, Some(Value::text(&text)));
            }
            ToApp::Fire { event, value, .. } if event == "submit" => submitted = value,
            _ => {}
        }
    }
    assert_eq!(text, "127draft");
    assert_eq!(submitted, Some(Value::text("127draft")));
}

/// An entry bound to view state (`ui.TextInput(entry: true, bind: draft)`, Chat's composer) sends
/// what it holds, lets go of it, and takes the very next typing without a click to put the
/// keyboard back: what the person types after a send is the next message, never the sent words
/// with more typed after them. The app's `bound` value for the emptied draft — its own reading of
/// what the send left — never takes the person's new words away, either.
#[test]
fn a_bound_entry_takes_the_next_typing_after_it_sends() {
    use wire::Event;
    let mut page = bound_page(
        "ui.TextInput",
        &[
            ("placeholder", Value::text("Message #general")),
            ("entry", Value::Bool(true)),
        ],
        Value::text("hello"),
    );
    if let Some(ToUi::Open { tree, .. }) = page.first_mut() {
        tree.children[0]
            .events
            .insert("submit".to_owned(), Event::default());
    }
    let (mut app, mut harness) = drawn(&page);
    harness.click_named("field").expect("the composer is drawn");
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_control().as_deref(),
        Some("field"),
        "the click put the keyboard in the composer"
    );
    // Enter submits what the field holds; the entry clears itself and the app hears both.
    harness.key("Enter");
    drawn_window(&mut harness).flush();
    harness.relayout();
    let heard = sent(&mut app);
    assert!(
        heard.iter().any(|message| matches!(
            message,
            ToApp::Fire { key, event, value: Some(Value::Text(text)), .. }
                if key == "field" && event == "submit" && text == "hello"
        )),
        "the send carried the words the field held: {heard:?}"
    );
    assert_eq!(
        drawn_window(&mut harness).focused_control().as_deref(),
        Some("field"),
        "the entry kept the keyboard after it submitted"
    );
    assert_eq!(
        shown_value(&harness, "Field").as_deref(),
        Some(""),
        "the entry let go of what it sent"
    );
    // The app ran the send and reads its draft back as empty, as the cleared field told it: the
    // field keeps holding nothing, never the sent words pushed back on it.
    send(
        &mut app,
        &[
            ToUi::Took { fired: 1 },
            ToUi::Bound {
                level: Level::Root,
                key: "field".to_owned(),
                value: Value::text(""),
                acked: 1,
            },
        ],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    // The next words land in the field at once, with no click to bring the keyboard back.
    harness.type_text("and then");
    harness.relayout();
    assert_eq!(
        shown_value(&harness, "Field").as_deref(),
        Some("and then"),
        "the entry took the next typing without being clicked into again"
    );
    // What the person typed after the send is a fresh draft, sent as its own message: the second
    // send carries the new words alone, never the words already sent.
    harness.key("Enter");
    drawn_window(&mut harness).flush();
    let second = sent(&mut app);
    assert!(
        second.iter().any(|message| matches!(
            message,
            ToApp::Fire { key, event, value: Some(Value::Text(text)), .. }
                if key == "field" && event == "submit" && text == "and then"
        )),
        "the second send carried the new words alone: {second:?}"
    );
}

/// A `RichInput` composer (as `std.composer` builds it) submits on Enter and Ctrl+Enter, keeps
/// unsent edits when a send fails (no clearing `ToUi::Bound`), clears when the app sends an empty
/// `ToUi::Bound` after success, and sends the next turn without concatenating the previous prompt.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "end-to-end composer send, failure retention, and clear sequence"
)]
fn a_rich_composer_repeats_sends_with_enter_and_ctrl_enter_and_keeps_draft_on_failure() {
    use wire::Event;
    let rich = |text: &str| {
        Value::Rich(wire::rich::RichText {
            blocks: if text.is_empty() {
                Vec::new()
            } else {
                vec![wire::rich::Block {
                    kind: "paragraph".to_owned(),
                    text: text.to_owned(),
                    ..wire::rich::Block::default()
                }]
            },
            ..wire::rich::RichText::default()
        })
    };
    let mut page = bound_page(
        "ui.RichInput",
        &[("placeholder", Value::text("Ask your assistant"))],
        rich(""),
    );
    if let Some(ToUi::Open { tree, .. }) = page.first_mut() {
        tree.kind = "row".to_owned();
        tree.children[0]
            .props
            .insert("fill".to_owned(), Value::Bool(true));
        let mut send = UiNode::empty("ui.Button", "send");
        send.props.insert("label".to_owned(), Value::text("Send"));
        send.events.insert("press".to_owned(), Event::default());
        tree.children.push(send);
        tree.children[0]
            .events
            .insert("submit".to_owned(), Event::default());
    }
    let (mut app, mut harness) = drawn(&page);
    harness.click_named("field").expect("the composer is drawn");
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_control().as_deref(),
        Some("field"),
        "the click focused the rich composer"
    );

    // 1. Type first prompt and submit with Enter.
    harness.type_text("What can you do?");

    // The draft and Send share one inset surface, even when a focused draft changes width.
    for (size, theme) in [
        ((360, 640), ui::Theme::dark()),
        ((1280, 800), ui::Theme::light()),
    ] {
        harness.set_theme(theme);
        harness.resize(size).expect("the composer lays out");
        harness.relayout();
        let rects = widget_rects(drawn_window(&mut harness).body.as_ref());
        let (row, draft, send) = (rects["page"], rects["field"], rects["send"]);
        assert!(
            draft.width() > 0.0 && send.width() > 0.0,
            "{size:?}: {rects:?}"
        );
        assert!(row.x0 < draft.x0, "draft left inset at {size:?}: {rects:?}");
        assert!(draft.x1 < send.x0, "gap before Send at {size:?}: {rects:?}");
        assert!(send.x1 < row.x1, "Send right inset at {size:?}: {rects:?}");
        assert_eq!(
            shown_value(&harness, "Field").as_deref(),
            Some("What can you do?")
        );
    }
    press(&mut harness, &[], "Enter");
    let first = told(&mut app);
    let mut acked = first
        .iter()
        .filter(|message| matches!(message, ToApp::EditRich { .. } | ToApp::SpliceRich { .. }))
        .count() as u64;
    assert!(
        first.iter().any(|message| matches!(
            message,
            ToApp::Fire { key, event, .. } if key == "field" && event == "submit"
        )),
        "Enter submitted the first turn: {first:?}"
    );

    // 2. Simulate a failed send: the app acknowledges the press (`Took`) without clearing the
    //    bound draft. The unsent text stays intact and can be edited and retried with Ctrl+Enter.
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    drawn_window(&mut harness).receive();
    harness.relayout();
    assert_eq!(
        shown_value(&harness, "Field").as_deref(),
        Some("What can you do?"),
        "a failed send keeps the unsent draft in the composer"
    );
    harness.type_text(" Please");
    press(&mut harness, &["ctrl"], "Enter");
    let retry = told(&mut app);
    acked += retry
        .iter()
        .filter(|message| matches!(message, ToApp::EditRich { .. } | ToApp::SpliceRich { .. }))
        .count() as u64;
    assert!(
        retry.iter().any(|message| matches!(
            message,
            ToApp::Fire { key, event, .. } if key == "field" && event == "submit"
        )),
        "Ctrl+Enter submitted the retried turn: {retry:?}"
    );
    assert_eq!(
        shown_value(&harness, "Field").as_deref(),
        Some("What can you do? Please"),
        "the retried composer carried the preserved draft plus the new suffix"
    );
    assert!(
        retry.iter().any(|message| matches!(
            message,
            ToApp::SpliceRich { at: 16, insert, .. } if insert == " "
        )),
        "the retry spliced right after the preserved 16-char draft: {retry:?}"
    );

    // 3. The app's foreign send succeeds and runs `.then(set(draft, RichText("")))`, sending an
    //    empty `ToUi::Bound`. The focused composer clears and takes the next turn cleanly.
    send(
        &mut app,
        &[
            ToUi::Took { fired: 2 },
            ToUi::Bound {
                level: Level::Root,
                key: "field".to_owned(),
                value: rich(""),
                acked,
            },
        ],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    assert_eq!(
        shown_value(&harness, "Field").as_deref(),
        Some(""),
        "successful send clears the focused composer"
    );
    assert_eq!(
        drawn_window(&mut harness).focused_control().as_deref(),
        Some("field"),
        "the composer keeps focus after clearing"
    );

    // 4. Type the next turn without clicking again and submit with Enter: no concatenation.
    harness.type_text("do tilo_do {\"path\":\"so.tilo.tasks#new_task\"}");
    press(&mut harness, &[], "Enter");
    let next = told(&mut app);
    assert_eq!(
        shown_value(&harness, "Field").as_deref(),
        Some("do tilo_do {\"path\":\"so.tilo.tasks#new_task\"}"),
        "the second turn contains only the fresh prompt, never concatenated with the first"
    );
    assert!(
        next.iter().any(|message| matches!(
            message,
            ToApp::EditRich { edits, .. }
                if edits.base.blocks.is_empty()
                    && edits.now.blocks.first().map(|b| b.text.as_str()) == Some("d")
        ) || matches!(
            message,
            ToApp::SpliceRich { at: 0, insert, .. } if insert == "d"
        )),
        "the second turn started fresh at offset 0: {next:?}"
    );
    assert!(
        next.iter().any(|message| matches!(
            message,
            ToApp::Fire { key, event, .. } if key == "field" && event == "submit"
        )),
        "Enter submitted the second turn: {next:?}"
    );
}

/// A list window: a shell whose overview lists rows, declaring where the window's search goes.
fn searching_list_page(rows: i64) -> Vec<ToUi> {
    let mut list = UiNode::empty("ui.VirtualList", "list");
    list.props.insert("in_column".to_owned(), Value::Bool(true));
    let mut overview = UiNode::empty(PART, "shell#overview");
    overview
        .props
        .insert("name".to_owned(), Value::text("overview"));
    overview.children.push(list);
    let mut shell = shell_node(
        "shell",
        &[
            ("content_kind", Value::text("document")),
            ("overview_title", Value::text("All notes")),
            ("overview_count", Value::Int(rows)),
        ],
        vec![("overview", vec![overview])],
    );
    shell
        .events
        .insert("search".to_owned(), crate::Event::default());
    vec![
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: shell,
            front: None,

            capture_protected: false,
        },
        ToUi::Rows {
            level: Level::Root,
            list: "list".to_owned(),
            len: u32::try_from(rows).expect("a list's length"),
            start: 0,
            keys: vec!["notes/a".to_owned()],
            rows: vec![UiNode::empty("ui.ListItem", "notes/a")],
        },
    ]
}

#[test]
fn the_window_s_search_narrows_the_list_its_frame_declares() {
    use ui::widget::{InPlace, Queryable, SearchDriver};
    let (mut app, mut window) = window();
    send(&mut app, &searching_list_page(40));
    window.receive();
    assert_eq!(
        InPlace::of(&mut window),
        InPlace::Query,
        "the frame says where the search goes, so the bar narrows the list"
    );
    let mut driver = SearchDriver::default();
    driver.open(InPlace::Query);
    let touched = driver.drive(
        &mut window,
        "pla",
        ui::widget::FindOptions::default(),
        None,
        false,
    );
    assert!(touched, "the search reached the app");
    window.flush();
    let Some(ToApp::Fire {
        event,
        key,
        value: Some(value),
        ..
    }) = told(&mut app).pop()
    else {
        panic!("the window told the app what the search holds");
    };
    assert_eq!((event.as_str(), key.as_str()), ("search", "shell"));
    assert_eq!(value, Value::text("pla"));
    // The app answers with the rows the search left, and the window counts them of the rows the
    // list had before anything was typed.
    send(
        &mut app,
        &[ToUi::RowsChanged {
            level: Level::Root,
            list: "list".to_owned(),
            len: 3,
            changes: Vec::new(),
        }],
    );
    window.receive();
    assert_eq!(
        Queryable::query_count(&window),
        Some(ui::widget::FilterCount::new(3, 40)),
        "3 of 40"
    );
    // Closing the search widens the list again.
    driver.drive(
        &mut window,
        "",
        ui::widget::FindOptions::default(),
        None,
        true,
    );
    window.flush();
    assert!(
        told(&mut app).iter().any(|message| matches!(
            message,
            ToApp::Fire { event, value: Some(value), .. }
                if event == "search" && *value == Value::text("")
        )),
        "closing the search widens the list again"
    );
    assert_eq!(
        InPlace::of(&mut window),
        InPlace::Query,
        "the search closes, the frame stays"
    );
}

fn action_shell(listing: bool) -> Vec<ToUi> {
    use wire::Event;
    let part = |name: &str| {
        let mut node = UiNode::empty(PART, &format!("shell#{name}"));
        node.props.insert("name".to_owned(), Value::text(name));
        node
    };
    let mut button = UiNode::empty(&kind("Button"), "shell#new");
    button
        .props
        .insert("label".to_owned(), Value::text("New note"));
    button.events.insert(
        "press".to_owned(),
        Event {
            invokes: Some(crate::Invocation {
                resource: "tasks:1".to_owned(),
                key: None,
                action: "new".to_owned(),
                press: None,
                whole: false,
            }),
            ..Event::default()
        },
    );
    let mut actions = part("actions");
    actions.children.push(button);
    let mut overview = part("overview");
    if listing {
        let mut row = UiNode::empty(&kind("ListRow"), "shell#row");
        row.props.insert("title".to_owned(), Value::text("First"));
        overview.children.push(row);
    } else {
        let mut state = UiNode::empty(&kind("EmptyState"), "shell#none");
        state
            .props
            .insert("title".to_owned(), Value::text("No notes yet"));
        overview.children.push(state);
    }
    let mut content = part("content");
    let mut unopened = UiNode::empty(&kind("EmptyState"), "shell#unopened");
    unopened
        .props
        .insert("title".to_owned(), Value::text("No note open"));
    content.children.push(unopened);
    let mut shell = UiNode::empty(&kind("NavShell"), "shell");
    shell.children.extend([overview, content, actions]);
    let mut target = doc();
    target.id = "1".to_owned();
    target.ty = "test.tasks".to_owned();
    vec![
        ToUi::Open {
            level: Level::Root,
            target,
            tree: shell,
            front: None,

            capture_protected: false,
        },
        ToUi::Actions(catalogue_of("New note", None)),
    ]
}

fn identity_named(harness: &ui::headless::Driver, name: &str) -> Option<String> {
    harness
        .a11y_nodes()
        .into_iter()
        .find(|(_, node)| node.label() == Some(name))
        .and_then(|(_, node)| node.author_id().map(str::to_owned))
}

/// A window whose bar holds a button, whose body holds a row with one, and whose content holds a
/// composed view's button, each running an action the app publishes, and the catalogue that
/// publishes them, as two batches: the view first, the actions after its first frame, as an app
/// that loads its records publishes them.
fn late_bar_and_row() -> (Vec<ToUi>, Vec<ToUi>) {
    use wire::Event;
    let button = |key: &str, label: &str, action: &str| {
        let mut node = UiNode::empty(&kind("Button"), key);
        node.props.insert("label".to_owned(), Value::text(label));
        node.events.insert(
            "press".to_owned(),
            Event {
                invokes: Some(crate::Invocation {
                    resource: "tl:test.tasks:root-Workspace".to_owned(),
                    key: None,
                    action: action.to_owned(),
                    press: None,
                    whole: false,
                }),
                ..Event::default()
            },
        );
        node
    };
    let part = |name: &str, children: Vec<UiNode>| {
        let mut node = UiNode::empty(PART, &format!("shell#{name}"));
        node.props.insert("name".to_owned(), Value::text(name));
        node.children = children;
        node
    };
    let mut row = UiNode::empty("stack", "shell#row");
    row.children.push(button("shell#done", "Done", "done"));
    // A view the app composes into its own (a call of another view), holding a button of its own.
    let mut call = UiNode::empty("fragment", "shell#composed");
    let mut body = UiNode::empty("stack", "shell#composed~body");
    body.children
        .push(button("shell#compose", "Compose", "compose"));
    call.children.push(body);
    // A shell's part holds one view: the row and the composed view stand in one column.
    let mut column = UiNode::empty("stack", "shell#column");
    column.children = vec![row, call];
    let content = part("content", vec![column]);
    let mut shell = UiNode::empty(&kind("NavShell"), "shell");
    shell.children.extend([
        part("overview", Vec::new()),
        content,
        part("actions", vec![button("shell#new", "New note", "new")]),
    ]);
    let mut target = doc();
    target.id = "tl:test.tasks:root-Workspace".to_owned();
    target.ty = "test.tasks".to_owned();
    let view = vec![ToUi::Open {
        level: Level::Root,
        target,
        tree: shell,
        front: None,
        capture_protected: false,
    }];
    let actions = vec![ToUi::Actions(catalogue_actions(
        "tl:test.tasks:root-Workspace",
        &[
            ("new", "New note"),
            ("done", "Done"),
            ("compose", "Compose"),
        ],
    ))];
    (view, actions)
}

/// The catalogue `resource` publishes with the actions `(id, label)`, as the window receives it.
fn catalogue_actions(resource: &str, actions: &[(&str, &str)]) -> Vec<u8> {
    use tilo_actions::{ActionSpec, OperationKind, ResourceSpec};
    let mut spec = ResourceSpec::new(resource, "test.tasks", "Tasks");
    for (id, label) in actions {
        let action = ActionSpec::operation(
            *id,
            *label,
            OperationKind::Effect,
            "test.create",
            &serde_json::json!({}),
        )
        .unwrap();
        spec = spec.with_action(action);
    }
    crate::catalogue::whole(&tilo_actions::api::survey(&[spec]))
}

/// Press the control named `name` as an assistive technology activates it, which is the press
/// the control's identity answers, and answer what the app heard of it.
fn press_named(app: &mut local::End, harness: &mut ui::headless::Driver, name: &str) -> Vec<ToApp> {
    let node = named_node(harness, name);
    harness
        .perform_a11y_action(node, &tilo_ui_base::a11y::Action::Activate)
        .unwrap_or_else(|why| panic!("{name:?} answers its identity: {why}"));
    drawn_window(harness).flush();
    sent(app)
}

/// An app publishes its actions after its window's first frame: the bar's button and the row's are
/// built again where they stand and run their actions through the action API, where the frame
/// before they ran the view's own event.
#[test]
fn a_control_binds_an_action_published_after_the_first_frame() {
    let (mut app, mut window) = window();
    let (view, actions) = late_bar_and_row();
    send(&mut app, &view);
    window.receive();
    assert!(
        window.failed().is_none(),
        "the window refused the view: {:?}",
        window.failed()
    );
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.relayout();
    // Nothing is published yet: each control names the action its view runs and presses its own
    // event, which the app answers.
    for name in ["New note", "Done", "Compose"] {
        assert_eq!(
            identity_named(&harness, name).as_deref(),
            Some(if name == "New note" {
                "tl:test.tasks:root-Workspace\u{1f}new"
            } else if name == "Done" {
                "tl:test.tasks:root-Workspace\u{1f}done"
            } else {
                "tl:test.tasks:root-Workspace\u{1f}compose"
            }),
            "{name:?} says what its view runs"
        );
        let unbound = press_named(&mut app, &mut harness, name);
        assert!(
            unbound
                .iter()
                .any(|message| matches!(message, ToApp::Fire { event, .. } if event == "press")),
            "{name:?} presses the view's own event: {unbound:?}"
        );
        assert!(
            !unbound
                .iter()
                .any(|message| matches!(message, ToApp::Invoke { .. })),
            "and nothing runs through the action API: {unbound:?}"
        );
    }

    // The actions arrive: the controls are built again in their place, and each runs its action
    // through the API, as the catalogue lists it.
    send(&mut app, &actions);
    drawn_window(&mut harness).receive();
    harness.relayout();
    for (name, action) in [
        ("New note", "new"),
        ("Done", "done"),
        ("Compose", "compose"),
    ] {
        let ran = press_named(&mut app, &mut harness, name);
        assert!(
            ran.iter().any(|message| matches!(
                message,
                ToApp::Invoke { address, .. } if address.resource == "tl:test.tasks:root-Workspace"
                    && address.action == action
            )),
            "{name:?} runs its action through the API: {ran:?}"
        );
    }
}

/// An action the app stops publishing takes its control's binding with it: the control runs the
/// view's own event again, as the first frame did.
#[test]
fn a_withdrawn_action_leaves_its_control_unbound() {
    let (mut app, mut window) = window();
    let (view, actions) = late_bar_and_row();
    send(&mut app, &view);
    send(&mut app, &actions);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.relayout();
    let bound = press_named(&mut app, &mut harness, "Done");
    assert!(
        bound.iter().any(|message| matches!(
            message,
            ToApp::Invoke { address, .. } if address.action == "done"
        )),
        "the published action's control runs it: {bound:?}"
    );

    // The app publishes other actions only: the ones it offered are withdrawn.
    send(
        &mut app,
        &[ToUi::Actions(catalogue_actions(
            "tl:test.tasks:root-Workspace",
            &[("new", "New note")],
        ))],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    let ran = press_named(&mut app, &mut harness, "Done");
    assert!(
        ran.iter()
            .any(|message| matches!(message, ToApp::Fire { event, .. } if event == "press")),
        "the press is the view's own again: {ran:?}"
    );
    assert!(
        !ran.iter()
            .any(|message| matches!(message, ToApp::Invoke { .. })),
        "and nothing runs through the action API: {ran:?}"
    );
}

fn named_node(harness: &ui::headless::Driver, name: &str) -> ui::accesskit::NodeId {
    harness
        .a11y_node_named(name)
        .unwrap_or_else(|| panic!("the window draws {name:?}"))
}

#[test]
fn the_first_item_moves_the_windows_action_and_not_what_it_does() {
    let (mut app, mut window) = window();
    send(&mut app, &action_shell(false));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.relayout();
    // The one record it acts on and the action, as the app publishes them at its API: the
    // address an agent reads and runs it by.
    let identity = "tasks:1\u{1f}new";
    assert_eq!(
        identity_named(&harness, "New note").as_deref(),
        Some(identity),
        "the bar's button says what it does: {:?}",
        harness
            .a11y_nodes()
            .into_iter()
            .filter_map(|(_, node)| Some((node.label()?.to_owned(), node.author_id()?.to_owned())))
            .collect::<Vec<_>>()
    );
    let in_the_bar = named_node(&harness, "New note");

    // The first note: the window's columns come back, and the action stands in their header row.
    send(&mut app, &action_shell(true));
    drawn_window(&mut harness).receive();
    harness.relayout();
    let in_the_columns = named_node(&harness, "New note");
    assert_ne!(
        in_the_bar, in_the_columns,
        "the window drew the control again, so the node id found before it is gone"
    );
    assert_eq!(
        identity_named(&harness, "New note").as_deref(),
        Some(identity),
        "and what it does is where it was, whatever the window composed around it"
    );
    // One control of one action drawn in two places keeps a node each, so no two nodes of the tree
    // share an id.
    let ids: Vec<u64> = harness
        .a11y_nodes()
        .into_iter()
        .map(|(id, _)| id.0)
        .collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(ids.len(), unique.len(), "every node keeps an id of its own");
}

/// A list's entry clears once what was typed in it is made: the app answers the submit by setting
/// the bound text back to nothing, while the field still holds its caret at the end of what was
/// typed. The window shows the empty entry, the keyboard still in it, and takes the next item.
#[test]
fn an_entry_the_app_clears_after_its_submit_takes_the_next_item() {
    use wire::Event;
    let mut page = bound_page(
        "ui.TextInput",
        &[
            ("entry", Value::Bool(true)),
            ("placeholder", Value::text("New task for today")),
        ],
        Value::text(""),
    );
    if let Some(ToUi::Open { tree, .. }) = page.first_mut() {
        tree.children[0]
            .events
            .insert("submit".to_owned(), Event::default());
    }
    let (mut app, mut harness) = drawn(&page);
    harness.click_named("field").expect("the entry is drawn");
    harness.type_text("Repot");
    press(&mut harness, &[], "Enter");
    let first = told(&mut app);
    let acked = first
        .iter()
        .filter_map(|message| match message {
            ToApp::Splice { seq, .. } => Some(*seq),
            _ => None,
        })
        .max()
        .unwrap_or_default();
    assert!(
        first.iter().any(|message| matches!(
            message,
            ToApp::Fire { event, value: Some(value), .. }
                if event == "submit" && value == &Value::text("Repot")
        )),
        "the entry submits what was typed: {first:?}"
    );
    // The app made the item and empties the entry, as `add_entry`'s `set(typed, "")` does.
    send(
        &mut app,
        &[
            ToUi::Bound {
                level: Level::Root,
                key: "field".to_owned(),
                value: Value::text(""),
                acked,
            },
            ToUi::Took { fired: 1 },
        ],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    assert_eq!(
        shown_value(&harness, "Field").unwrap_or_default(),
        "",
        "the entry is empty again"
    );
    harness.type_text("Sow");
    press(&mut harness, &[], "Enter");
    assert!(
        told(&mut app).iter().any(|message| matches!(
            message,
            ToApp::Fire { event, value: Some(value), .. }
                if event == "submit" && value == &Value::text("Sow")
        )),
        "the cleared entry takes the next item"
    );
}

/// What the app's connection heard at it reaches the window's toolkit once, in the order it was
/// heard; what does not read leaves the window showing the app.
#[test]
fn what_the_app_heard_at_it_reaches_the_toolkit_once() {
    use ui::component_lifecycle::Heard;
    let (mut app, mut window) = window();
    let step = Heard::Interaction(tilo_actions::SemanticInteraction {
        version: tilo_actions::INTERACTION_VERSION,
        invocation: tilo_actions::InvocationId::new(),
        sequence: 1,
        actor: tilo_actions::Acting::person("bo"),
        phase: tilo_actions::InteractionPhase::Applying,
        action: tilo_actions::InteractionAction {
            id: "create".into(),
            label: "Create".into(),
            app: None,
            step: None,
            creates: None,
            did: None,
        },
        resource: tilo_actions::ActionResource {
            id: "tasks.tracker".into(),
            kind: "tasks.tracker".into(),
            label: "Tasks".into(),
        },
        anchor: tilo_actions::InteractionAnchor::SemanticControl { id: "add".into() },
        group: None,
    });
    let heard = |heard: &Heard| ToUi::Heard(serde_json::to_vec(heard).expect("encodes"));
    send(&mut app, &[heard(&step), ToUi::Heard(b"not json".to_vec())]);
    send(&mut app, &titled_page());
    window.receive();
    assert_eq!(window.take_heard(), vec![step]);
    assert!(window.take_heard().is_empty(), "taken once");
    assert!(
        window.composed().is_some(),
        "the window still shows the app"
    );
}

#[test]
fn a_window_awaits_its_apps_first_view_and_a_part_awaits_nothing() {
    use ui::widget::AwaitsContent as _;
    let (mut app, mut window) = window();
    assert!(
        window.awaits_content(),
        "keys typed before the app's first view wait for it"
    );
    send(&mut app, &[ToUi::Loading]);
    window.receive();
    assert!(
        window.awaits_content(),
        "the loading state is no view of the app's"
    );
    send(&mut app, &titled_page());
    window.receive();
    assert!(!window.awaits_content(), "the view stands: keys go to it");
    let (_app, end) = local::pair();
    let part = AppWindow::part(Box::new(end));
    assert!(
        !part.awaits_content(),
        "a part of a shell holds back none of the shell's keys"
    );
}

/// A shell's part takes its view's patches into what they change: the text a patch set shows, a
/// place a patch put on the row, and what a patch took away, while the tree it holds is the one the
/// whole view draws.
#[test]
fn a_part_shows_what_each_patch_changed_as_its_whole_view_draws_it() {
    let text = |key: &str, value: &str| {
        let mut node = UiNode::empty("ui.Text", key);
        node.props.insert("value".to_owned(), Value::text(value));
        node
    };
    let place = |key: &str, title: &str| {
        let mut page = UiNode::empty("page", &format!("{key}-page"));
        page.children.push(text(&format!("{key}-title"), title));
        let mut embed = UiNode::empty("embed", key);
        embed.children.push(page);
        embed
    };
    let mut places = UiNode::empty("fragment", "places");
    places.children = vec![place("a", "Alpha"), place("b", "Beta")];
    let mut strip = UiNode::empty("row", "strip");
    strip.children.push(places);
    let mut tree = UiNode::empty("stack", "shell");
    tree.children.push(strip);

    let (mut app, end) = local::pair();
    let mut part = AppWindow::part(Box::new(end));
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: tree.clone(),
            front: None,
            capture_protected: false,
        }],
    );
    part.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(part), (1280, 800));
    harness.relayout();
    node_named(&harness, "Alpha");

    let path = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
    let steps = [
        vec![wire::Patch::SetProp {
            path: path(&["strip", "places", "a", "a-page", "a-title"]),
            name: "value".to_owned(),
            value: Some(Value::text("Alpha, renamed")),
        }],
        vec![wire::Patch::Insert {
            parent: path(&["strip", "places"]),
            index: 2,
            node: place("c", "Gamma"),
        }],
        vec![wire::Patch::Remove {
            parent: path(&["strip", "places", "b", "b-page"]),
            key: "b-title".to_owned(),
        }],
    ];
    for patches in steps {
        for patch in &patches {
            patch.clone().apply(&mut tree).expect("the patch applies");
        }
        send(
            &mut app,
            &[ToUi::Patch {
                level: Level::Root,
                patches,
            }],
        );
        drawn_window(&mut harness).receive();
        harness.relayout();
        assert_eq!(
            drawn_window(&mut harness).composed(),
            Some(&crate::reconcile::normalize_shown(&tree)),
        );
    }
    node_named(&harness, "Alpha, renamed");
    node_named(&harness, "Gamma");
    assert!(
        harness.a11y_node_named("Beta").is_none(),
        "what a patch took away is gone"
    );
}

/// A text field the view leaves empty is named by the words it shows — whether the frame that
/// draws it is the window's first or one a patch brought when a person picks another place. A
/// person, a walk and a screen reader reach the field by those words.
#[test]
fn a_fields_words_name_it_in_the_first_frame_and_in_one_a_patch_brings() {
    let field = |key: &str| {
        let mut field = UiNode::empty("ui.TextInput", key);
        field.props.insert("bind".to_owned(), Value::text("value"));
        field.props.insert(
            "placeholder".to_owned(),
            Value::text("What is this alarm for?"),
        );
        field.binding = Some(crate::Binding {
            field: None,
            kind: None,
            name: String::new(),
        });
        field
    };
    let place = |key: &str, title: &str| {
        let mut page = UiNode::empty("page", &format!("{key}-page"));
        let mut heading = UiNode::empty("ui.Text", &format!("{key}-title"));
        heading.props.insert("value".to_owned(), Value::text(title));
        page.children.push(heading);
        page.children.push(field(&format!("{key}-field")));
        let mut embed = UiNode::empty("embed", key);
        embed.children.push(page);
        embed
    };
    let mut places = UiNode::empty("fragment", "places");
    places.children = vec![place("timers", "Timers")];
    let mut tree = UiNode::empty("stack", "shell");
    tree.children.push(places);

    let (mut app, end) = local::pair();
    let mut part = AppWindow::part(Box::new(end));
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: tree.clone(),
            front: None,
            capture_protected: false,
        }],
    );
    part.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(part), (1280, 800));
    harness.relayout();
    node_named(&harness, "What is this alarm for?");

    // Another place: the pane the person was in is taken away and the next one inserted, as the
    // app's window patches the place a person picks.
    let path = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
    let patches = vec![
        wire::Patch::Remove {
            parent: path(&["places"]),
            key: "timers".to_owned(),
        },
        wire::Patch::Insert {
            parent: path(&["places"]),
            index: 0,
            node: place("alarms", "Alarms"),
        },
    ];
    for patch in &patches {
        patch.clone().apply(&mut tree).expect("the patch applies");
    }
    send(
        &mut app,
        &[ToUi::Patch {
            level: Level::Root,
            patches,
        }],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    node_named(&harness, "Alarms");
    node_named(&harness, "What is this alarm for?");
}

/// What an app's run waits on a person for is asked on the system's own permission prompt, naming
/// the action and who asked for it, and the person's choice there is the answer the app hears.
#[test]
fn an_ask_is_the_systems_prompt_and_its_choice_answers_the_app() {
    let mut page = titled_page();
    page.push(ToUi::Ask(Some(wire::Ask {
        action: "Search".to_owned(),
        invoker: "Ada".to_owned(),
    })));
    let (mut app, mut harness) = drawn(&page);
    node_named(&harness, "Allow “Search”? requested by Ada");
    let always = node_named(&harness, "Always allow");
    harness
        .perform_a11y_action(always, &tilo_ui_base::a11y::Action::Activate)
        .expect("the prompt offers to always allow");
    drawn_window(&mut harness).flush();
    let answers: Vec<Answer> = told(&mut app)
        .into_iter()
        .filter_map(|message| match message {
            ToApp::Answer(answer) => Some(answer),
            _ => None,
        })
        .collect();
    assert_eq!(answers, vec![Answer::Always]);
}

/// A field the app marks as where the person types next (a search a press showed) takes the
/// keyboard when it appears, and a field without the mark leaves the keyboard where it is.
#[test]
fn a_field_marked_autofocus_takes_the_keyboard_when_it_appears() {
    let plain = bound_page("ui.TextInput", &[], Value::text(""));
    let (mut app, mut harness) = drawn(&plain);
    assert_eq!(drawn_window(&mut harness).focused_field(), None);
    let search = bound_page(
        "ui.TextInput",
        &[
            ("autofocus", Value::Bool(true)),
            ("placeholder", Value::text("Search YouTube")),
        ],
        Value::text(""),
    );
    send(&mut app, &search);
    drawn_window(&mut harness).receive();
    harness.relayout();
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("field"),
        "the keyboard is in the search field, where the person types next"
    );
}

/// A part's field marked autofocus takes the keyboard when its view appears, as a window's does:
/// the part shows the detail level alone.
#[test]
fn a_parts_field_marked_autofocus_takes_the_keyboard() {
    let (_app, mut harness) = drawn_part(&[("autofocus", Value::Bool(true))]);
    harness.relayout();
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("detail~field"),
        "the part's field takes the keyboard, where the person types next"
    );
}

/// A password (protected) field's typed value never reaches the tree a window exports: the a11y
/// bridge redacts it before the tree leaves the window, so the session's `says` — which reads the
/// trees app windows export — never says what the person typed there.
#[test]
fn a_secret_fields_typed_value_never_reaches_the_exported_tree() {
    let secret = "hunter2-not-in-the-tree";
    let (mut app, mut harness) = drawn(&bound_page(
        "ui.TextInput",
        &[
            ("secret", Value::Bool(true)),
            ("placeholder", Value::text("Password")),
        ],
        Value::text(""),
    ));
    harness
        .click_named("field")
        .expect("the password field is drawn");
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("field"),
        "the click put the keyboard in the password field"
    );
    harness.type_text(secret);
    harness.relayout();
    drawn_window(&mut harness).flush();
    // The app hears the password, as it must to keep it: the window's own channel carries it.
    let typed: String = told(&mut app)
        .iter()
        .filter_map(|message| match message {
            ToApp::Splice { insert, .. } => Some(insert.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(typed, secret, "the app hears what the person typed");
    let nodes = harness.a11y_nodes();
    assert!(
        nodes.iter().all(|(_, node)| {
            node.value() != Some(secret)
                && node.label() != Some(secret)
                && node.description() != Some(secret)
        }),
        "a protected field's value never reaches the exported tree: {:?}",
        nodes
            .iter()
            .filter_map(|(_, node)| node.value())
            .collect::<Vec<_>>()
    );
    let field = nodes
        .iter()
        .find(|(_, node)| node.role() == ui::accesskit::Role::PasswordInput)
        .map(|(_, node)| node)
        .expect("the password field is in the tree");
    assert_eq!(
        field.value(),
        None,
        "the tree names the field, never the password in it"
    );
}

/// A view drawn in the session (the shell's bar, a part's menu, the lock) takes the keyboard when
/// the surface that draws it says it holds it, as a window gains the focus: the field the person
/// types in next has it, with no press to put it there first.
#[test]
fn a_surface_that_takes_the_keyboard_focuses_the_field_to_type_in() {
    let (_app, mut harness) = drawn_part(&[]);
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field(),
        None,
        "nothing holds the keyboard before the surface says it does"
    );
    // A surface the session draws starts without the keyboard; the compositor gives it to the one
    // over the desktop, and the app hears it then.
    assert!(
        harness.set_keyboard_held(false),
        "the surface starts without the keyboard"
    );
    assert!(
        harness.set_keyboard_held(true),
        "the surface took the keyboard"
    );
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("detail~field"),
        "the keyboard went to the field the person types in"
    );
}

/// A part showing one field with `props`, drawn and laid out as a window's tree is.
fn drawn_part(props: &[(&str, Value)]) -> (local::End, ui::headless::Driver) {
    let mut control = UiNode::empty("ui.TextInput", "field");
    control.binding = Some(crate::Binding {
        field: Some(("doc/notes:a".to_owned(), "field".to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: "Field".to_owned(),
    });
    control
        .props
        .insert("bind".to_owned(), Value::text("value"));
    for (name, value) in props {
        control.props.insert((*name).to_owned(), value.clone());
    }
    let mut page = UiNode::empty("stack", "page");
    page.children.push(control);
    let (mut app, end) = local::pair();
    let mut window = AppWindow::part(Box::new(end));
    send(
        &mut app,
        &[
            ToUi::Open {
                level: Level::Detail,
                target: doc(),
                tree: page,
                front: None,
                capture_protected: false,
            },
            ToUi::Bound {
                level: Level::Detail,
                key: "field".to_owned(),
                value: Value::text(""),
                acked: 0,
            },
        ],
    );
    window.receive();
    let harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    (app, harness)
}

/// The editor holding the keyboard turns to another record (a deck's next slide): the keyboard
/// leaves it, so what the person types next never lands in a record they did not choose.
#[test]
fn a_bound_editor_that_turns_to_another_record_gives_the_keyboard_up() {
    let (mut app, mut harness) = drawn(&bound_page_to(
        "ui.TextInput",
        &[("autofocus", Value::Bool(true))],
        Value::text("first slide"),
        "doc/notes:a",
    ));
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("field")
    );
    let _ = sent(&mut app);

    // The same editor, the same key, the next record's field.
    send(
        &mut app,
        &bound_page_to(
            "ui.TextInput",
            &[],
            Value::text("second slide"),
            "doc/notes:b",
        ),
    );
    let window = drawn_window(&mut harness);
    window.receive();
    window.flush();
    harness.relayout();
    harness.relayout();
    let told = told(&mut app);
    assert!(
        told.iter()
            .any(|message| matches!(message, ToApp::Focus { at: None })),
        "the app is told the keyboard left the field: {told:?}"
    );
    assert_eq!(
        drawn_window(&mut harness).focused_field(),
        None,
        "typing no longer lands in the editor that turned"
    );
}

/// A view ends the edit the keyboard is in (`blur()`): the window asks the field to let go, as
/// closing its editor does.
#[test]
fn a_view_ends_the_edit_the_keyboard_is_in() {
    let (mut app, mut harness) = drawn(&bound_page_to(
        "ui.TextInput",
        &[("autofocus", Value::Bool(true))],
        Value::text("typed"),
        "doc/notes:a",
    ));
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("field")
    );
    send(&mut app, &[ToUi::Focus { key: None }]);
    drawn_window(&mut harness).receive();
    harness.relayout();
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field(),
        None,
        "the field the view ended is no longer the keyboard's"
    );
}

/// A player in the view that holds a picture-in-picture request, as a view's declared player
/// does when the person presses its control.
#[derive(Default)]
struct AskingPlayer {
    ask: std::cell::RefCell<Option<tilo_ui_base::widget::PictureInPictureAsk>>,
}

impl tilo_ui_base::widget::Widget for AskingPlayer {
    tilo_ui_base::provides!(dyn tilo_ui_base::widget::PictureInPictureProvider);

    fn sync(&mut self, _: &tilo_ui_base::widget::AppModel, _: &tilo_ui_base::widget::ModelPath) {}

    fn build_layout(
        &mut self,
        taffy: &mut ui::taffy::TaffyTree<()>,
        _: &tilo_ui_base::Theme,
        _: &mut std::collections::HashMap<ui::taffy::NodeId, *mut dyn tilo_ui_base::widget::Widget>,
    ) -> ui::taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt as _;
        taffy.leaf_node(ui::taffy::Style::default())
    }

    fn name(&self) -> &'static str {
        "AskingPlayer"
    }
}

impl tilo_ui_base::widget::PictureInPictureProvider for AskingPlayer {
    fn wants_picture_in_picture(&self) -> bool {
        self.ask.borrow().is_some()
    }

    fn take_picture_in_picture(&self) -> Option<tilo_ui_base::widget::PictureInPictureAsk> {
        self.ask.borrow_mut().take()
    }
}

/// A player's picture-in-picture request reaches the floating surface, at whatever depth the
/// view's containers nest it: the surface mirrors the app's own player element with the role a
/// small video above the window has, shaped like the picture.
#[test]
fn a_players_picture_in_picture_request_becomes_a_floating_surface() {
    let region = ui::kurbo::Rect::new(24.0, 64.0, 744.0, 469.0);
    let aspect = region.width() / region.height();
    let asking = AskingPlayer::default();
    *asking.ask.borrow_mut() = Some(tilo_ui_base::widget::PictureInPictureAsk {
        region,
        aspect,
        title: "Why every magnet you own is lying to you".to_owned(),
    });
    let mut page = AppWindow::new(Box::new(local::pair().1), Vec::new());
    page.set_app_id("so.tilo.video");
    page.body = Box::new(
        Stack::stack()
            .fill_width()
            .fill_height()
            .push_part(part(Box::new(asking), Fit::fill(1.0))),
    );
    let ask =
        ui::floating_surface::FloatingSurfaceWidgetExt::take_floating_surface_request(&mut page)
            .expect("the player's request reaches the floating surface");
    assert_eq!(
        ask.role,
        ui::floating_surface::FloatingRole::PictureInPicture
    );
    assert_eq!(ask.title, "Why every magnet you own is lying to you");
    assert_eq!(
        ask.source,
        ui::floating_surface::FloatingSource::AppElement {
            app_id: "so.tilo.video".to_owned(),
            element_id: "video_surface".to_owned(),
            region,
        },
        "the surface mirrors the app's own player where it stands"
    );
    assert_eq!(ask.aspect_ratio, Some(aspect));
    assert!(
        (ask.preferred_size.height - 360.0 / aspect).abs() < 0.01,
        "the surface keeps the picture's shape: {:?}",
        ask.preferred_size
    );
    assert!(
        ui::floating_surface::FloatingSurfaceWidgetExt::take_floating_surface_request(&mut page)
            .is_none(),
        "one press makes one surface"
    );
}

/// A page in the view that shows the video its engine reports, as a browser's page does: the
/// engine answers what video it shows, and the window's session keeps the answer.
fn page_showing_a_video(
    rect: ui::kurbo::Rect,
) -> (tilo_ui_model::widget::WebView, tilo_ui_webview::PageHandle) {
    let engine = tilo_webview::test_engine::TestEngine::new();
    engine.set_media_element(Some(tilo_webview::MediaElementInfo {
        element_id: "video:1".to_owned(),
        viewport_rect: [0.1, 0.2, 0.5, 0.3],
        intrinsic_size: [1280, 720],
        label: "A talk on maps".to_owned(),
    }));
    let session: tilo_ui_webview::PageHandle = std::rc::Rc::new(std::cell::RefCell::new(Some(
        tilo_page_engine::PageSession::new(engine.clone()),
    )));
    let mut view =
        tilo_ui_model::widget::WebView::new(engine).with_page(Some(std::rc::Rc::clone(&session)));
    view.place(rect);
    (view, session)
}

#[test]
fn a_focused_web_page_leaves_close_and_cycle_to_the_shell() {
    use tilo_webview::{WebViewCommand, test_engine::TestEngine};
    let (_app, mut page) = window();
    let engine = TestEngine::new();
    page.page
        .borrow_mut()
        .replace(tilo_page_engine::PageSession::new(engine.clone()));
    let web = tilo_ui_model::widget::WebView::new(engine.clone())
        .with_page(Some(std::rc::Rc::clone(&page.page)));
    page.body = Box::new(web);
    let mut driver = ui::headless::Driver::new(ui::State::new(), Box::new(page), (800, 640));
    driver.click_at(120.0, 90.0);
    let page_keys = || {
        engine
            .commands()
            .into_iter()
            .filter(|cmd| matches!(cmd, WebViewCommand::Key { down: true, .. }))
            .count()
    };
    press(&mut driver, &[], "w");
    assert_eq!(page_keys(), 1, "the site can still take ordinary input");
    press(&mut driver, &["command"], "w");
    press(&mut driver, &["command"], "Tab");
    assert_eq!(page_keys(), 1, "tab commands stay with the shell");
}

/// A page's picture-in-picture request reaches the floating surface the way a player's does:
/// the window mirrors the page's video where the page draws it, at the picture's shape. The
/// view asks its engine what video the page shows, and floats it once the answer is here.
#[test]
fn a_web_views_picture_in_picture_request_becomes_a_floating_surface() {
    let rect = ui::kurbo::Rect::new(0.0, 100.0, 1_000.0, 600.0);
    let (mut video, _session) = page_showing_a_video(rect);
    video.set_pip(true);
    let mut page = AppWindow::new(Box::new(local::pair().1), Vec::new());
    page.set_app_id("so.tilo.browser");
    page.body = Box::new(
        Stack::stack()
            .fill_width()
            .fill_height()
            .push_part(part(Box::new(video), Fit::fill(1.0))),
    );
    // The window asks the page what video it shows; the answer reaches its session, and the
    // next look floats it.
    assert!(
        ui::floating_surface::FloatingSurfaceWidgetExt::take_floating_surface_request(&mut page)
            .is_none(),
        "the video the page shows is asked for first"
    );
    let ask =
        ui::floating_surface::FloatingSurfaceWidgetExt::take_floating_surface_request(&mut page)
            .expect("the page's request reaches the floating surface");
    assert_eq!(
        ask.role,
        ui::floating_surface::FloatingRole::PictureInPicture
    );
    assert_eq!(ask.title, "A talk on maps");
    assert_eq!(
        ask.source,
        ui::floating_surface::FloatingSource::AppElement {
            app_id: "so.tilo.browser".to_owned(),
            element_id: "video_surface".to_owned(),
            region: ui::kurbo::Rect::new(100.0, 200.0, 600.0, 350.0),
        },
        "the surface mirrors the page's video where the page draws it"
    );
    assert!(
        (ask.aspect_ratio.unwrap_or_default() - 1280.0 / 720.0).abs() < 0.001,
        "the surface keeps the picture's shape: {:?}",
        ask.aspect_ratio
    );
    assert!(
        ui::floating_surface::FloatingSurfaceWidgetExt::take_floating_surface_request(&mut page)
            .is_none(),
        "one press makes one surface"
    );
    assert_eq!(
        ui::floating_surface::FloatingSurfaceWidgetExt::active_floating_surface_ids(&page),
        ["so.tilo.browser:picture-in-picture"],
        "the window keeps the surface while its view floats the picture"
    );
}

/// A player in the view that holds the sound it decoded, as a view's declared player does while a
/// video plays.
#[derive(Default)]
struct SoundingPlayer {
    audio: std::cell::RefCell<Vec<i16>>,
}

impl tilo_ui_base::widget::Widget for SoundingPlayer {
    tilo_ui_base::provides!(dyn tilo_ui_base::widget::AudioTapProvider);

    fn sync(&mut self, _: &tilo_ui_base::widget::AppModel, _: &tilo_ui_base::widget::ModelPath) {}

    fn build_layout(
        &mut self,
        taffy: &mut ui::taffy::TaffyTree<()>,
        _: &tilo_ui_base::Theme,
        _: &mut std::collections::HashMap<ui::taffy::NodeId, *mut dyn tilo_ui_base::widget::Widget>,
    ) -> ui::taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt as _;
        taffy.leaf_node(ui::taffy::Style::default())
    }

    fn name(&self) -> &'static str {
        "SoundingPlayer"
    }
}

impl tilo_ui_base::widget::AudioTapProvider for SoundingPlayer {
    fn take_audio(&self) -> Vec<i16> {
        std::mem::take(&mut *self.audio.borrow_mut())
    }
}

/// The sound a player decoded reaches the host that plays it, at whatever depth the view's
/// containers nest it, and once: the host writes it to every place the session's outputs name.
#[test]
fn a_players_sound_reaches_the_host_that_plays_it() {
    let sounding = SoundingPlayer::default();
    sounding.audio.borrow_mut().extend([17_i16, -17, 42, 0]);
    let mut page = AppWindow::new(Box::new(local::pair().1), Vec::new());
    page.body = Box::new(
        Stack::stack()
            .fill_width()
            .fill_height()
            .push_part(part(Box::new(sounding), Fit::fill(1.0))),
    );
    assert_eq!(page.take_audio(), [17_i16, -17, 42, 0]);
    assert!(page.take_audio().is_empty(), "the sound is taken once");
}

#[test]
fn a_refusal_in_the_opening_batch_reaches_the_new_shell() {
    let (mut app, mut window) = window();
    let mut batch = titled_page();
    let reason = "The file chooser couldn't be shown. Try again.";
    batch.insert(
        0,
        ToUi::Notice {
            words: Words::Plain(reason.into()),
            kind: wire::NoticeKind::Error,
            undo: false,
        },
    );
    send(&mut app, &batch);
    window.receive();
    assert_eq!(window.shell_mut().unwrap().toast_text(), Some(reason));
}

/// What a tilolang app says in passing (`notice`) is the window bar's notice: the bar shows its
/// words where its location stands, assistive technology hears it without being interrupted, it
/// leaves by itself after its time or when the app takes it down, and the undo it offers reaches
/// the app as the person's undo.
#[test]
#[expect(clippy::too_many_lines, reason = "one notice's whole life in the bar")]
fn a_notice_the_app_says_shows_in_its_bar_leaves_by_itself_and_its_undo_reaches_the_app() {
    use tilo_process_services::time::{Duration, testing::with_monotonic_time};
    let words = "Copied work@example.com code";
    let (mut app, mut said_window) = window();
    said_window.receive();
    let mut harness =
        ui::headless::Driver::new(ui::State::new(), Box::new(said_window), (900, 700));
    harness.present_in_window_bar();
    let start = tilo_process_services::time::now();
    with_monotonic_time(start, || {
        send(
            &mut app,
            &[ToUi::Notice {
                words: Words::Plain(words.to_owned()),
                kind: wire::NoticeKind::Success,
                undo: false,
            }],
        );
        drawn_window(&mut harness).receive();
        harness.relayout();
    });
    assert_eq!(
        ui::window_toolbar::notice().map(|notice| notice.text),
        Some(words.to_owned()),
        "the bar shows what the app said"
    );
    let shown = harness
        .window_bar_notice(900.0)
        .expect("the notice stands in the bar");
    assert_eq!(shown.text, words, "with the app's words whole");
    // Assistive technology hears it, without being interrupted: the bar's notice is a polite
    // live region.
    let heard = harness
        .window_bar_accessibility(900.0)
        .into_iter()
        .find(|node| node.name.as_deref() == Some(words))
        .expect("the bar tells assistive technology what it says");
    assert_eq!(
        heard.live,
        Some(tilo_ui_base::a11y::Politeness::Polite),
        "a passing notice waits for a pause to be read"
    );

    // Its time runs out and the bar lets it go, without the app saying anything more.
    let gone = start + Duration::from_secs(5);
    with_monotonic_time(gone, || harness.relayout());
    assert_eq!(
        ui::window_toolbar::notice(),
        None,
        "a notice leaves by itself after a few seconds"
    );

    // The app takes one down early by saying nothing: a copy that finished is no longer news.
    with_monotonic_time(gone, || {
        send(
            &mut app,
            &[ToUi::Notice {
                words: Words::Plain("Copying the folder…".to_owned()),
                kind: wire::NoticeKind::Info,
                undo: false,
            }],
        );
        drawn_window(&mut harness).receive();
        harness.relayout();
    });
    assert!(
        ui::window_toolbar::notice().is_some(),
        "the app says what is under way"
    );
    with_monotonic_time(gone, || {
        send(
            &mut app,
            &[ToUi::Notice {
                words: Words::Plain(String::new()),
                kind: wire::NoticeKind::Info,
                undo: false,
            }],
        );
        drawn_window(&mut harness).receive();
        harness.relayout();
    });
    assert_eq!(
        ui::window_toolbar::notice(),
        None,
        "and takes it down early by saying nothing"
    );

    // A notice with the undo it offers carries the button beside it, and the press is the app's
    // undo: what the window sends is the same undo the person's Ctrl+Z is.
    let (mut undo_app, mut undo_window) = window();
    undo_window.receive();
    let mut undo_harness =
        ui::headless::Driver::new(ui::State::new(), Box::new(undo_window), (900, 700));
    undo_harness.present_in_window_bar();
    let start = tilo_process_services::time::now();
    with_monotonic_time(start, || {
        send(
            &mut undo_app,
            &[ToUi::Notice {
                words: Words::Plain("Removed Piranesi".to_owned()),
                kind: wire::NoticeKind::Info,
                undo: true,
            }],
        );
        drawn_window(&mut undo_harness).receive();
        undo_harness.relayout();
    });
    let shown = undo_harness
        .window_bar_notice(900.0)
        .expect("the notice offers the undo");
    assert_eq!(
        shown
            .buttons
            .iter()
            .map(|button| button.name.as_str())
            .collect::<Vec<_>>(),
        ["Undo"],
        "its one button is the undo: {shown:?}"
    );
    undo_harness
        .click_window_notice_action(900.0, 0)
        .expect("the undo takes the press");
    undo_harness.relayout();
    drawn_window(&mut undo_harness).flush();
    assert!(
        sent(&mut undo_app).contains(&ToApp::Undo),
        "pressing it is the app's undo"
    );
}

/// One coded picture of a call, as a device's camera sends it: colour at `width` by `height`,
/// encoded by the real encoder, for the window to decode where it draws.
#[cfg(not(target_arch = "wasm32"))]
fn coded_picture(person: &str, source: wire::CallPictureSource) -> wire::CallPicture {
    let (width, height): (u16, u16) = (32, 32);
    let mut config = media::EncoderConfig::new(media::StreamCodec::H264, 32, 32, 30);
    config.bitrate_bps = 500_000;
    let mut encoder = media::RealtimeEncoder::new(&config).expect("an encoder");
    let rgba = vec![80_u8; 32 * 32 * 4];
    let units = encoder
        .encode(media::InputFrame::Packed(&rgba), std::time::Duration::ZERO)
        .expect("a frame encodes");
    let unit = units.first().expect("one picture");
    let object = ui::native_media::PictureUnit {
        keyframe: unit.keyframe,
        codec: ui::native_media::PictureCodec::H264,
        width,
        height,
        payload: &unit.data,
    }
    .to_object(ui::native_media::PictureLayer::Mid, 1, 0);
    wire::CallPicture {
        person: person.to_owned(),
        stream: format!("{person}/camera"),
        source,
        object,
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_call_picture_is_drawn_where_its_tile_reads_and_forgotten_when_it_stops_showing() {
    let person = "ab".repeat(32);
    let slot = tilo_ui_media_widgets::call_slot(&person, CallSource::Camera);
    ui::live_pictures::forget(&slot);
    let (mut app, mut window) = window();
    send(
        &mut app,
        &[ToUi::CallPictures {
            shown: vec![wire::CallShown {
                person: person.clone(),
                source: wire::CallPictureSource::Camera,
            }],
            pictures: vec![coded_picture(&person, wire::CallPictureSource::Camera)],
        }],
    );
    assert!(window.receive());
    let frame = ui::live_pictures::get(&slot).expect("the tile reads the frame it shows");
    assert_eq!((frame.width, frame.height), (32, 32));

    send(
        &mut app,
        &[ToUi::CallPictures {
            shown: Vec::new(),
            pictures: Vec::new(),
        }],
    );
    assert!(window.receive());
    assert!(
        ui::live_pictures::get(&slot).is_none(),
        "a tile nobody shows keeps no frame"
    );
}

/// A view the app declared `protect capture` for: the window draws it as a secret's, so every
/// capture leaves it out, and opening a view that declares nothing again makes it capturable.
#[test]
fn a_window_showing_a_protected_view_is_withheld_from_captures() {
    let open = |protected| {
        vec![ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: UiNode::empty("stack", "page"),
            front: None,
            capture_protected: protected,
        }]
    };
    let (_app, harness) = drawn(&open(true));
    assert!(
        harness.capture_protected(),
        "the window keeps what it shows"
    );

    let (_app, harness) = drawn(&open(false));
    assert!(!harness.capture_protected());

    // A detail view that declares it protects the window over what the root view shows.
    let mut page = open(false);
    page.push(ToUi::Open {
        level: Level::Detail,
        target: doc(),
        tree: UiNode::empty("stack", "detail"),
        front: None,
        capture_protected: true,
    });
    let (_app, harness) = drawn(&page);
    assert!(
        harness.capture_protected(),
        "one view of the window is enough"
    );
}

/// The window makes the page private before the app sends its view. Its first frame,
/// including a profile error, must be withheld even if the view itself declares nothing.
#[test]
fn a_private_page_protects_the_first_frame_of_an_ordinary_view() {
    let page = [
        ToUi::PageFor {
            invoker: page_owner(),
            request_id: 1,
            request: br#"{"op":"private"}"#.to_vec(),
        },
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: UiNode::empty("stack", "page"),
            front: None,
            capture_protected: false,
        },
    ];
    let (_app, harness) = drawn(&page);
    assert!(harness.capture_protected());
}

#[test]
fn switching_profiles_answers_any_page_call_left_on_the_previous_profile() {
    let (mut app, mut window) = window();
    let ordinary = tilo_webview::test_engine::TestEngine::new();
    window
        .page
        .borrow_mut()
        .replace(tilo_page_engine::PageSession::new(ordinary.clone()));
    send(
        &mut app,
        &[
            ToUi::PageFor {
                invoker: page_owner(),
                request_id: 40,
                request: br#"{"op":"navigate","url":"https://example.test/first"}"#.to_vec(),
            },
            ToUi::PageFor {
                invoker: page_owner(),
                request_id: 41,
                request: br#"{"op":"private"}"#.to_vec(),
            },
        ],
    );
    window.receive();
    window.send_turn();
    assert_eq!(
        ordinary.current_uri().as_deref(),
        Some("https://example.test/first")
    );
    assert!(window.capture_protected());
    let answers: Vec<_> = sent(&mut app)
        .into_iter()
        .filter_map(|message| match message {
            ToApp::PageAnswer {
                request_id: 40,
                answer,
            } => Some(answer),
            _ => None,
        })
        .collect();
    assert_eq!(answers.len(), 1);
    let answer: serde_json::Value = serde_json::from_slice(&answers[0]).expect("the answer");
    assert_eq!(answer["code"], "refused", "{answer}");
}

/// The shell stands a window for the picture a view floats, and the page's video moving in the
/// app's own window is told once: the surface mirrors where the video stands, follows it when it
/// scrolls, and stands still when nothing moved.
#[test]
fn a_floating_picture_is_drawn_where_the_shell_stands_it_and_follows_its_source() {
    use ui::floating_surface::FloatingSurfaceWidgetExt as _;
    let rect = ui::kurbo::Rect::new(0.0, 100.0, 1_000.0, 600.0);
    let (mut video, _session) = page_showing_a_video(rect);
    video.set_pip(true);
    let mut page = AppWindow::new(Box::new(local::pair().1), Vec::new());
    page.set_app_id("so.tilo.browser");
    page.body = Box::new(
        Stack::stack()
            .fill_width()
            .fill_height()
            .push_part(part(Box::new(video), Fit::fill(1.0))),
    );
    let _ = page.take_floating_surface_request();
    let _ = page.take_floating_surface_request();

    let id = "so.tilo.browser:picture-in-picture";
    let window = ui::kurbo::Rect::new(600.0, 120.0, 960.0, 322.5);
    let content = ui::kurbo::Rect::new(608.0, 128.0, 952.0, 314.5);
    page.on_floating_surface_host_message(&FloatingSurfaceHostMessage::PrepareSurface {
        id: id.to_owned(),
        token: "t0k3n".to_owned(),
        rect: ui::floating_surface::protocol_rect_array(window),
        content_rect: ui::floating_surface::protocol_rect_array(content),
        transfer_covered: false,
        coordinate_offset: [0.0, 0.0],
    });
    let presentations = page.floating_surface_presentations();
    assert_eq!(presentations.len(), 1, "the picture is the one surface");
    assert_eq!(presentations[0].id, id);
    assert_eq!(presentations[0].window_rect, window);
    assert_eq!(presentations[0].content_rect, content);

    // Where the video stands is told once, and again only when the page moved it.
    assert_eq!(
        page.take_floating_surface_source_updates(),
        vec![(
            id.to_owned(),
            ui::kurbo::Rect::new(100.0, 200.0, 600.0, 350.0)
        )]
    );
    assert!(
        page.take_floating_surface_source_updates().is_empty(),
        "a picture that stands where it did is not told again"
    );
    assert!(
        page.floating_surface_moves_on_drag(id),
        "the person drags the picture where they want it"
    );
    assert!(
        !page.floating_surface_moves_on_drag("so.tilo.browser:call"),
        "a card with controls of its own is not dragged by its body"
    );

    // The shell returns the picture: nothing of it is left to draw or to move.
    page.on_floating_surface_host_message(&FloatingSurfaceHostMessage::Closed {
        id: id.to_owned(),
    });
    assert!(page.floating_surface_presentations().is_empty());
    assert!(page.take_floating_surface_source_updates().is_empty());
}

/// A card given on its own, as playback's live view gives one, over the window: its title, its
/// cover carried in its address, and its meta lines.
fn now_playing_card() -> UiNode {
    // A 1×1 PNG, carried in its address: the cover is here on the card's first frame.
    const COVER: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let mut card = UiNode::empty(&kind("MediaCard"), "now-playing");
    card.props.insert(
        "item".to_owned(),
        Value::Ref(ResourceRef {
            id: "playback".to_owned(),
            ty: "playback.Playback".to_owned(),
        }),
    );
    card.props
        .insert("title".to_owned(), Value::text("Low Light"));
    card.props.insert(
        "picture".to_owned(),
        Value::Picture(wire::Picture {
            src: COVER.to_owned(),
        }),
    );
    card.props.insert(
        "meta".to_owned(),
        Value::List(vec![Value::text("Hanna Berg"), Value::text("This device")]),
    );
    card
}

/// The page the card is drawn on, as its view's root: a stack that holds it.
fn page_of(children: Vec<UiNode>) -> Vec<ToUi> {
    let mut page = UiNode::empty("stack", "page");
    page.children = children;
    vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: page,
        front: None,

        capture_protected: false,
    }]
}

/// The card's accessibility node, with the bounds it is drawn at.
fn card_bounds(harness: &ui::headless::Driver) -> (Option<String>, ui::kurbo::Rect) {
    let named = node_named(harness, "Low Light");
    let node = harness.a11y_node(named).expect("the card's node");
    let bounds = node.bounds().expect("the card is drawn");
    (
        node.value().map(str::to_owned),
        ui::kurbo::Rect::new(bounds.x0, bounds.y0, bounds.x1, bounds.y1),
    )
}

/// A card a view gives on its own, not as a grid's item, is a card all the same: its title names
/// it, its meta lines are what it says, and its cover stands a grid column's width with the text
/// under it. (A lone card used to build nothing at all.)
#[test]
fn a_media_card_given_on_its_own_is_drawn_as_a_card() {
    let (_app, mut harness) = drawn(&page_of(vec![now_playing_card()]));
    let broken = drawn_window(&mut harness).broken_components();
    assert!(broken.is_empty(), "the card builds: {broken:?}");
    let (value, bounds) = card_bounds(&harness);
    assert_eq!(
        value.as_deref(),
        Some("Hanna Berg, This device"),
        "the card says its meta lines"
    );
    let column = ui::widget::MediaSize::Regular.extent(&tilo_ui_base::Theme::dark());
    assert!(
        (bounds.width() - column).abs() < 1.0,
        "a card on its own is a grid column wide, not the page's: {bounds:?}"
    );
    assert!(
        bounds.height() > bounds.width(),
        "its cover stands square with its title and meta under it: {bounds:?}"
    );
}

/// A layout a view gave a `ui.ContextMenu`: a right-click anywhere in the layout opens the menu at
/// the pointer, and the row chosen runs the action the view bound to it, as a row's own menu does,
/// from the same shared area. The menu takes no place of its own in the layout.
#[test]
fn a_right_click_on_a_layout_opens_the_menu_its_view_placed() {
    use wire::Event;
    let mut choose = UiNode::empty("ui.MenuItem", "new");
    choose
        .props
        .insert("label".to_owned(), Value::text("New workspace"));
    choose.events.insert("choose".to_owned(), Event::default());
    let mut menu = UiNode::empty("ui.ContextMenu", "menu");
    menu.children.push(choose);
    let mut held = UiNode::empty("stack", "held");
    held.props.insert("fill".to_owned(), Value::Float(1.0));
    let mut layout = UiNode::empty("layers", "layers");
    layout.props.insert("fill".to_owned(), Value::Float(1.0));
    layout.children = vec![menu, held];
    let (mut app, mut harness) = drawn(&page_of(vec![layout]));
    assert!(
        !harness
            .a11y_nodes()
            .iter()
            .any(|(_, node)| node.label().is_some_and(|label| label == "New workspace")),
        "the menu stands closed until it is opened"
    );
    harness.right_click_at(640.0, 400.0);
    harness.relayout();
    let row = node_named(&harness, "New workspace");
    let bounds = harness
        .a11y_node(row)
        .and_then(|node| node.bounds())
        .expect("the row stands at the pointer");
    assert!(
        bounds.x0 >= 400.0 && bounds.y0 >= 200.0 && bounds.x1 <= 1000.0 && bounds.y1 <= 800.0,
        "the menu opens where the right-click landed: {bounds:?}"
    );
    let (x, y) = (
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    assert!(
        matches!(&fired(&mut app)[..], [ToApp::Fire { key, event, .. }] if key == "new" && event == "choose"),
        "choosing the row runs the action the view bound to it: {:?}",
        sent(&mut app)
    );
}

/// A layout's menu rows are built again when the app publishes their action after the first
/// frame: the menu a layout keeps closed holds the rows the view made then, and choosing one runs
/// the action through the API once it is offered.
#[test]
fn a_context_menus_rows_bind_the_actions_offered_after_the_first_frame() {
    use wire::Event;
    let mut choose = UiNode::empty("ui.MenuItem", "new");
    choose
        .props
        .insert("label".to_owned(), Value::text("New workspace"));
    choose.events.insert(
        "choose".to_owned(),
        Event {
            invokes: Some(crate::Invocation {
                resource: "tl:test.tasks:root-Workspace".to_owned(),
                key: None,
                action: "new".to_owned(),
                press: None,
                whole: false,
            }),
            ..Event::default()
        },
    );
    let mut menu = UiNode::empty("ui.ContextMenu", "menu");
    menu.children.push(choose);
    let mut held = UiNode::empty("stack", "held");
    held.props.insert("fill".to_owned(), Value::Float(1.0));
    let mut layout = UiNode::empty("layers", "layers");
    layout.props.insert("fill".to_owned(), Value::Float(1.0));
    layout.children = vec![menu, held];
    let (mut app, mut window) = window();
    send(&mut app, &page_of(vec![layout]));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.relayout();
    // The actions arrive: the menu's row is built again even though the menu still stands closed.
    send(
        &mut app,
        &[ToUi::Actions(catalogue_actions(
            "tl:test.tasks:root-Workspace",
            &[("new", "New workspace")],
        ))],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    harness.right_click_at(640.0, 400.0);
    harness.relayout();
    let row = node_named(&harness, "New workspace");
    let bounds = harness
        .a11y_node(row)
        .and_then(|node| node.bounds())
        .expect("the row stands at the pointer");
    harness.click_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app).iter().any(|message| matches!(
            message,
            ToApp::Invoke { address, .. } if address.resource == "tl:test.tasks:root-Workspace"
                && address.action == "new"
        )),
        "choosing the row runs the action through the API: {:?}",
        sent(&mut app)
    );
}

/// A control the page itself holds runs at once, before any action is offered: its event is the
/// app's to answer as it stands, and the window holds nothing.
#[test]
fn a_page_buttons_press_goes_at_once_before_any_actions() {
    use wire::Event;
    let mut button = UiNode::empty(&kind("Button"), "go");
    button.props.insert("label".to_owned(), Value::text("Go"));
    button.events.insert(
        "press".to_owned(),
        Event {
            invokes: Some(crate::Invocation {
                resource: "tl:test.tasks:root-Workspace".to_owned(),
                key: None,
                action: "go".to_owned(),
                press: None,
                whole: false,
            }),
            ..Event::default()
        },
    );
    let (mut app, mut harness) = drawn(&page_of(vec![button]));
    let bounds = harness
        .a11y_node(node_named(&harness, "Go"))
        .and_then(|node| node.bounds())
        .expect("the button is drawn");
    harness.click_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    drawn_window(&mut harness).flush();
    assert!(
        drawn_window(&mut harness).held_answer.is_none(),
        "the window holds nothing the page itself answers"
    );
    assert!(
        fired(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Fire { key, .. } if key == "go")),
        "the press reaches the app at once"
    );
}

/// Chat and Mail declare the document commands directly in the window's menu slot.
#[test]
fn a_window_menu_runs_the_apps_own_commands() {
    let mut rename = UiNode::empty("ui.MenuItem", "rename");
    rename
        .props
        .insert("label".to_owned(), Value::text("Rename channel"));
    rename
        .events
        .insert("choose".to_owned(), wire::Event::default());
    let mut menu = UiNode::empty("ui.ContextMenu", "commands");
    menu.children.push(rename);
    let shell = shell_node(
        "channel",
        &[("title", Value::text("Studio"))],
        vec![
            ("menu", vec![menu]),
            ("content", vec![UiNode::empty("stack", "messages")]),
        ],
    );
    let (mut app, mut harness) = drawn(&[ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: shell,
        front: None,
        capture_protected: false,
    }]);
    assert!(drawn_window(&mut harness).broken_components().is_empty());
    press_named(&mut app, &mut harness, "More actions");
    harness.relayout();
    let messages = press_named(&mut app, &mut harness, "Rename channel");
    assert!(
        messages.iter().any(|message| matches!(message,
            ToApp::Fire { key, event, .. } if key == "rename" && event == "choose"
        )),
        "{messages:?}"
    );
}

/// A component that holds its own content (a card, a section) is no layout: a menu standing in its
/// view is not the card's, and the window says where a menu may stand instead of calling the
/// component undescribed.
#[test]
fn a_menu_in_a_components_own_view_says_where_it_may_stand() {
    let mut menu = UiNode::empty("ui.ContextMenu", "menu");
    menu.children.push(UiNode::empty("ui.MenuItem", "new"));
    let mut card = UiNode::empty("ui.Card", "card");
    card.props.insert("title".to_owned(), Value::text("Notes"));
    card.children = vec![menu];
    let (_app, mut harness) = drawn(&page_of(vec![card]));
    let broken = drawn_window(&mut harness).broken_components();
    assert!(
        broken.iter().any(|said| said
            == "ui.ContextMenu (menu): ContextMenu can only stand inside a layout or `ui.ListItem`"),
        "the window names where a menu may stand: {broken:?}"
    );
}

/// A view closes its window (`close()`, as a terminal whose shell exited does): the window asks
/// the shell to close its tab, as the person closing it does.
#[test]
fn a_view_closes_its_window_as_the_person_does() {
    let (mut app, mut harness) = drawn(&bound_page_to(
        "ui.TextInput",
        &[],
        Value::text("typed"),
        "doc/notes:a",
    ));
    let _ = ui::shell_tabs::take_requests();
    send(&mut app, &[ToUi::CloseWindow]);
    drawn_window(&mut harness).receive();
    assert!(
        ui::shell_tabs::take_requests()
            .iter()
            .any(|request| matches!(request, ui::shell_tabs::TabRequest::CloseThis)),
        "the window goes the way the shell closes any tab"
    );
}

/// The state that offers the window's primary action answers the person's pointer where it draws
/// that control, not only an assistive technology's activation: a click runs what the control
/// does, as the click on a button of the window's own body does.
#[test]
fn an_empty_states_offered_action_answers_a_pointer_press() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut nothing = UiNode::empty(&kind("EmptyState"), "shell#unopened");
    nothing
        .props
        .insert("title".to_owned(), Value::text("Nothing open"));
    send(&mut app, &chooser_page(vec![nothing]));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.present_in_window_bar();
    harness.relayout();
    harness.relayout();
    assert_eq!(
        state_in(
            drawn_window(&mut harness).composed().expect("the window"),
            "content"
        )
        .props
        .get("action"),
        Some(&Value::text("New note")),
        "the body's state offers the window's primary action"
    );
    // Where the state draws the control: the place assistive technology reads it at.
    let node = named_node(&harness, "New note");
    let bounds = harness
        .a11y_nodes()
        .into_iter()
        .find(|(id, _)| *id == node)
        .and_then(|(_, described)| described.bounds())
        .expect("the state's action is described where it stands");
    let (x, y) = (
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Invoke { .. } | ToApp::Fire { .. })),
        "the pointer press at the state's action reaches the app, as its activation does"
    );
}

/// The state's offered action answers the pointer where it draws it inside a page that scrolls,
/// too: a view of sections with the state under them, as an app's page holds it.
#[test]
fn a_states_offered_action_inside_a_scrolling_page_answers_a_pointer_press() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut page = UiNode::empty("page", "shell#page");
    let mut stack = UiNode::empty("stack", "shell#page-stack");
    stack.props.insert("gap".to_owned(), Value::text("group"));
    for at in 0..8 {
        let mut section = UiNode::empty(&kind("Text"), &format!("shell#section-{at}"));
        section
            .props
            .insert("value".to_owned(), Value::text(format!("Section {at}")));
        stack.children.push(section);
    }
    let mut nothing = UiNode::empty(&kind("EmptyState"), "shell#unopened");
    nothing
        .props
        .insert("title".to_owned(), Value::text("Nothing open"));
    nothing.props.insert("inline".to_owned(), Value::Bool(true));
    stack.children.push(nothing);
    page.children.push(stack);
    let mut scroll = UiNode::empty(&kind("Scroll"), "shell#scroll");
    scroll.children.push(page);
    send(&mut app, &chooser_page(vec![scroll]));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.present_in_window_bar();
    harness.relayout();
    harness.relayout();
    let node = named_node(&harness, "New note");
    let bounds = harness
        .a11y_nodes()
        .into_iter()
        .find(|(id, _)| *id == node)
        .and_then(|(_, described)| described.bounds())
        .expect("the state's action is described where it stands");
    let (x, y) = (
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Invoke { .. } | ToApp::Fire { .. })),
        "the pointer press at the state's action in the page reaches the app"
    );
}

/// A button a page holds under its sections answers the pointer, as one of the state's does: the
/// scroll and the page it is laid out in change nothing of where a press reaches.
#[test]
fn a_pages_button_answers_a_pointer_press() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut page = UiNode::empty("page", "shell#page");
    let mut stack = UiNode::empty("stack", "shell#page-stack");
    stack.props.insert("gap".to_owned(), Value::text("group"));
    for at in 0..6 {
        let mut section = UiNode::empty(&kind("Text"), &format!("shell#section-{at}"));
        section
            .props
            .insert("value".to_owned(), Value::text(format!("Section {at}")));
        stack.children.push(section);
    }
    let mut field = UiNode::empty(&kind("TextInput"), "shell#description");
    field
        .props
        .insert("placeholder".to_owned(), Value::text("Tidy my inbox"));
    stack.children.push(field);
    let mut button = UiNode::empty(&kind("Button"), "shell#draft");
    button
        .props
        .insert("label".to_owned(), Value::text("Draft it"));
    button
        .props
        .insert("role".to_owned(), Value::text("primary"));
    button.events.insert(
        "press".to_owned(),
        crate::Event {
            invokes: Some(crate::Invocation {
                resource: "1".to_owned(),
                key: None,
                action: "draft".to_owned(),
                press: None,
                whole: false,
            }),
            ..crate::Event::default()
        },
    );
    stack.children.push(button);
    page.children.push(stack);
    let mut scroll = UiNode::empty(&kind("Scroll"), "shell#scroll");
    scroll.children.push(page);
    send(&mut app, &chooser_page(vec![scroll]));
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.present_in_window_bar();
    harness.relayout();
    harness.relayout();
    let node = named_node(&harness, "Draft it");
    let bounds = harness
        .a11y_nodes()
        .into_iter()
        .find(|(id, _)| *id == node)
        .and_then(|(_, described)| described.bounds())
        .expect("the page's button is described where it stands");
    let (x, y) = (
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Invoke { .. } | ToApp::Fire { .. })),
        "the pointer press at the page's button reaches the app, at {x},{y}"
    );
}

#[test]
fn routine_saves_are_readable_without_a_visual_notice() {
    tilo_ui_base::i18n::I18nManager::init("en-US");
    let (mut app, mut page) = window();
    page.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(page), (900, 700));
    harness.present_in_window_bar();
    assert!(harness.a11y_node_named("Saved").is_none());

    send(&mut app, &[ToUi::Save(wire::SaveStatus::Saving)]);
    drawn_window(&mut harness).receive();
    harness.relayout();
    let saving = tilo_ui_base::i18n::widget_text("save-status-saving");
    let status = node_named(&harness, &saving);
    assert_eq!(ui::window_toolbar::notice(), None);

    send(&mut app, &[ToUi::Save(wire::SaveStatus::Saved)]);
    drawn_window(&mut harness).receive();
    harness.relayout();
    assert_eq!(node_named(&harness, "Saved"), status);
    assert!(harness.a11y_node_named(&saving).is_none());
    assert_eq!(ui::window_toolbar::notice(), None);
}

/// A save the store refused stands in the bar with "Try again", whose press is the app's
/// `SaveAgain`; one still under way says nothing, and the save that lands takes the failure down.
#[test]
fn a_refused_save_stands_in_the_bar_with_try_again_until_one_lands() {
    tilo_ui_base::i18n::I18nManager::init("en-US");
    let (mut app, mut saved_window) = window();
    saved_window.receive();
    let mut harness =
        ui::headless::Driver::new(ui::State::new(), Box::new(saved_window), (900, 700));
    harness.present_in_window_bar();

    send(&mut app, &[ToUi::Save(wire::SaveStatus::Saving)]);
    drawn_window(&mut harness).receive();
    harness.relayout();
    assert_eq!(
        ui::window_toolbar::notice(),
        None,
        "a save under way is no news: it may land at once"
    );

    send(
        &mut app,
        &[ToUi::Save(wire::SaveStatus::Failed(
            "The disk is full".to_owned(),
        ))],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    let shown = ui::window_toolbar::notice().expect("the bar says the save failed");
    assert_eq!(shown.text, "Save failed: The disk is full");
    assert_eq!(
        shown.actions.first().map(|action| action.name.as_str()),
        Some("Try again")
    );

    // The press is the app's own retry: the same `SaveAgain` a stalled save asks for.
    ui::window_toolbar::deliver(ui::window_toolbar::ToolbarEvent::Action {
        id: ui::SAVE_RETRY_ACTION.to_owned(),
    });
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::SaveAgain)),
        "Try again reaches the app"
    );

    send(&mut app, &[ToUi::Save(wire::SaveStatus::Saved)]);
    drawn_window(&mut harness).receive();
    harness.relayout();
    let shown = ui::window_toolbar::notice().expect("the save that ends the failure says so");
    assert_eq!(
        shown.text, "Saved",
        "the failure and its Try again are gone"
    );
    assert!(shown.actions.is_empty(), "and nothing asks to try again");

    // A save that failed for a reason the app keeps to itself is said in the window's words.
    send(
        &mut app,
        &[ToUi::Save(wire::SaveStatus::Failed(String::new()))],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    let shown = ui::window_toolbar::notice().expect("the bar says the save failed");
    assert_eq!(
        shown.text,
        "Save failed: Your latest changes are not stored yet."
    );
}

/// A press and the release that completes it, with a frame between them, still run the control:
/// the session draws between the two, as a pointer move asks for a frame, and the click must not
/// be lost to a widget a frame rebuilt. A control of the window's sidebar and one of a page
/// inside a scroll are tried the same way.
#[test]
fn a_press_with_a_frame_before_its_release_still_runs_the_control() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    let invoke = |action: &str| crate::Event {
        invokes: Some(crate::Invocation {
            resource: "1".to_owned(),
            key: None,
            action: action.to_owned(),
            press: None,
            whole: false,
        }),
        ..crate::Event::default()
    };
    let button = |key: &str, label: &str, action: &str| {
        let mut node = UiNode::empty(&kind("Button"), key);
        node.props.insert("label".to_owned(), Value::text(label));
        node.events.insert("press".to_owned(), invoke(action));
        node
    };
    let part = |name: &str, children: Vec<UiNode>| {
        let mut node = UiNode::empty(PART, &format!("shell#{name}"));
        node.props.insert("name".to_owned(), Value::text(name));
        node.children = children;
        node
    };
    let mut page = UiNode::empty("page", "shell#page");
    let mut stack = UiNode::empty("stack", "shell#page-stack");
    stack.props.insert("gap".to_owned(), Value::text("group"));
    for at in 0..6 {
        let mut section = UiNode::empty(&kind("Text"), &format!("shell#section-{at}"));
        section
            .props
            .insert("value".to_owned(), Value::text(format!("Section {at}")));
        stack.children.push(section);
    }
    stack
        .children
        .push(button("shell#page-button", "Page control", "page"));
    page.children.push(stack);
    let mut scroll = UiNode::empty(&kind("Scroll"), "shell#scroll");
    scroll.children.push(page);
    let mut shell = UiNode::empty(&kind("NavShell"), "shell");
    shell
        .props
        .insert("sidebar_title".to_owned(), Value::text("Notes"));
    shell.children.push(part(
        "sidebar",
        vec![button("shell#sidebar-button", "Sidebar control", "sidebar")],
    ));
    shell.children.push(part("content", vec![scroll]));
    let mut target = doc();
    target.id = "1".to_owned();
    target.ty = "test.tasks".to_owned();
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Root,
            target,
            tree: shell,
            front: None,
            capture_protected: false,
        }],
    );
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.present_in_window_bar();
    harness.relayout();
    harness.relayout();
    for (what, name) in [("sidebar", "Sidebar control"), ("page", "Page control")] {
        let node = named_node(&harness, name);
        let bounds = harness
            .a11y_nodes()
            .into_iter()
            .find(|(id, _)| *id == node)
            .and_then(|(_, described)| described.bounds())
            .unwrap_or_else(|| panic!("the {what} control is described where it stands"));
        let (x, y) = (
            f64::midpoint(bounds.x0, bounds.x1),
            f64::midpoint(bounds.y0, bounds.y1),
        );
        // What the open and the last click said is not this click's.
        let _ = sent(&mut app);
        harness.send(&tilo_ui_base::synthetic_input::cursor_moved(x, y));
        let _ = harness.poll_frame();
        harness.send(&tilo_ui_base::synthetic_input::mouse_press());
        let _ = harness.poll_frame();
        harness.send(&tilo_ui_base::synthetic_input::mouse_release());
        let _ = harness.poll_frame();
        drawn_window(&mut harness).flush();
        let heard = sent(&mut app)
            .into_iter()
            .any(|message| matches!(message, ToApp::Invoke { .. } | ToApp::Fire { .. }));
        assert!(
            heard,
            "the {what} control runs on a press a frame precedes the release of, at {x},{y}"
        );
    }
}

/// A press and the release that completes it still run the control when the app draws its window
/// again between them: the person's click is one gesture, whatever the frame in it replaced.
#[test]
fn a_press_still_runs_its_control_when_the_window_is_drawn_again_before_the_release() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    let page = |words: &str| {
        let mut page = UiNode::empty("page", "shell#page");
        let mut stack = UiNode::empty("stack", "shell#page-stack");
        stack.props.insert("gap".to_owned(), Value::text("group"));
        for at in 0..6 {
            let mut section = UiNode::empty(&kind("Text"), &format!("shell#section-{at}"));
            section.props.insert(
                "value".to_owned(),
                Value::text(if at == 0 {
                    words.to_owned()
                } else {
                    format!("Section {at}")
                }),
            );
            stack.children.push(section);
        }
        let mut button = UiNode::empty(&kind("Button"), "shell#page-button");
        button
            .props
            .insert("label".to_owned(), Value::text("Draft it"));
        button.events.insert(
            "press".to_owned(),
            crate::Event {
                invokes: Some(crate::Invocation {
                    resource: "1".to_owned(),
                    key: None,
                    action: "draft".to_owned(),
                    press: None,
                    whole: false,
                }),
                ..crate::Event::default()
            },
        );
        stack.children.push(button);
        page.children.push(stack);
        let mut scroll = UiNode::empty(&kind("Scroll"), "shell#scroll");
        scroll.children.push(page);
        scroll
    };
    let open = |words: &str| {
        let mut target = doc();
        target.id = "1".to_owned();
        target.ty = "test.tasks".to_owned();
        ToUi::Open {
            level: Level::Root,
            target,
            tree: chooser_shell(vec![page(words)]),
            front: None,
            capture_protected: false,
        }
    };
    send(&mut app, &[open("Before")]);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.present_in_window_bar();
    harness.relayout();
    harness.relayout();
    let node = named_node(&harness, "Draft it");
    let bounds = harness
        .a11y_nodes()
        .into_iter()
        .find(|(id, _)| *id == node)
        .and_then(|(_, described)| described.bounds())
        .expect("the page's button is described where it stands");
    let (x, y) = (
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    let _ = sent(&mut app);
    harness.send(&tilo_ui_base::synthetic_input::cursor_moved(x, y));
    let _ = harness.poll_frame();
    harness.send(&tilo_ui_base::synthetic_input::mouse_press());
    let _ = harness.poll_frame();
    // The app draws its window again while the button is held.
    send(&mut app, &[open("After")]);
    drawn_window(&mut harness).receive();
    harness.relayout();
    harness.send(&tilo_ui_base::synthetic_input::mouse_release());
    let _ = harness.poll_frame();
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Invoke { .. } | ToApp::Fire { .. })),
        "the press runs its control although the window was drawn again before the release"
    );
}

/// A control the window drew again under a pointer that did not move takes the press that
/// follows: the control it was built as is gone, and the one that stands in its place learns
/// where the pointer is before the press, so the person's click is not lost.
#[test]
fn a_control_the_window_drew_again_takes_a_press_the_pointer_has_not_moved_for() {
    let (mut app, window_end) = tilo_render_protocol::patch::local::pair();
    let mut window = AppWindow::new(Box::new(window_end), Vec::new());
    // The control is drawn as another node each time, as a view that numbers what it shows
    // does: the widget that stood at the pointer is gone, and a new one stands there.
    let open = |words: &str, drawn: &str| {
        let mut stack = UiNode::empty("stack", "shell#page-stack");
        stack.props.insert("gap".to_owned(), Value::text("group"));
        let mut section = UiNode::empty(&kind("Text"), "shell#section-0");
        section.props.insert("value".to_owned(), Value::text(words));
        stack.children.push(section);
        let mut button = UiNode::empty(&kind("Button"), drawn);
        button
            .props
            .insert("label".to_owned(), Value::text("Draft it"));
        button.events.insert(
            "press".to_owned(),
            crate::Event {
                invokes: Some(crate::Invocation {
                    resource: "1".to_owned(),
                    key: None,
                    action: "draft".to_owned(),
                    press: None,
                    whole: false,
                }),
                ..crate::Event::default()
            },
        );
        stack.children.push(button);
        let mut page = UiNode::empty("page", "shell#page");
        page.children.push(stack);
        let mut scroll = UiNode::empty(&kind("Scroll"), "shell#scroll");
        scroll.children.push(page);
        let mut target = doc();
        target.id = "1".to_owned();
        target.ty = "test.tasks".to_owned();
        ToUi::Open {
            level: Level::Root,
            target,
            tree: chooser_shell(vec![scroll]),
            front: None,
            capture_protected: false,
        }
    };
    send(&mut app, &[open("Before", "shell#page-button~1")]);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.present_in_window_bar();
    harness.relayout();
    harness.relayout();
    let node = named_node(&harness, "Draft it");
    let bounds = harness
        .a11y_nodes()
        .into_iter()
        .find(|(id, _)| *id == node)
        .and_then(|(_, described)| described.bounds())
        .expect("the page's button is described where it stands");
    let (x, y) = (
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    harness.send(&tilo_ui_base::synthetic_input::cursor_moved(x, y));
    let _ = harness.poll_frame();
    // The app draws its window again while the pointer rests where it is. Nothing lays the
    // window out again around it: what the app sent is what changes under the pointer.
    send(&mut app, &[open("After", "shell#page-button~2")]);
    drawn_window(&mut harness).receive();
    let _ = sent(&mut app);
    harness.send(&tilo_ui_base::synthetic_input::mouse_press());
    let _ = harness.poll_frame();
    harness.send(&tilo_ui_base::synthetic_input::mouse_release());
    let _ = harness.poll_frame();
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Invoke { .. } | ToApp::Fire { .. })),
        "the control built again at the pointer takes the press, at {x},{y}"
    );
}

/// A save that never settles speaks without the app saying anything and nobody touching the
/// window: the window asks the host's clock for a frame at the stall, and the frame it owes says
/// in the bar that the save still waits and asks the app to submit it again.
#[test]
fn a_save_that_never_settles_stalls_into_the_bar_with_no_input_and_no_frame() {
    use tilo_process_services::time::testing::with_monotonic_time;
    tilo_ui_base::i18n::I18nManager::init("en-US");
    let (mut app, mut saved_window) = window();
    saved_window.receive();
    let mut harness =
        ui::headless::Driver::new(ui::State::new(), Box::new(saved_window), (900, 700));
    harness.present_in_window_bar();

    let start = tilo_process_services::time::now();
    let after = |secs| {
        start
            .checked_add(tilo_process_services::time::Duration::from_secs(secs))
            .expect("the clock reaches it")
    };
    with_monotonic_time(start, || {
        send(&mut app, &[ToUi::Save(wire::SaveStatus::Saving)]);
        drawn_window(&mut harness).receive();
    });
    // What the window arrived showing settles, its frames a second apart; the save alone is
    // still under way.
    with_monotonic_time(after(2), || harness.relayout());
    with_monotonic_time(after(3), || harness.relayout());
    let saving = tilo_ui_base::i18n::widget_text("save-status-saving");
    let status = node_named(&harness, &saving);
    let quiet = with_monotonic_time(after(3), || harness.frame_schedule());
    // The window asks the host's clock for a frame at the stall by itself, as any widget with a
    // deadline does; the app says nothing more.
    let deadline = quiet
        .next_wake_deadline
        .expect("the window asks for the frame the stall is due at");
    assert_eq!(
        deadline,
        start
            .checked_add(ui::SAVE_STALL)
            .expect("the clock reaches it"),
        "the frame is due when the save has waited the stall"
    );
    assert_eq!(
        ui::window_toolbar::notice(),
        None,
        "nothing is said while the save may land"
    );

    // The frame the deadline owes: no input, no message from the app.
    let schedule = with_monotonic_time(deadline, || harness.frame_schedule());
    assert!(schedule.needs_redraw, "the due deadline is a frame owed");
    with_monotonic_time(deadline, || {
        drawn_window(&mut harness).flush();
        harness.relayout();
    });
    let shown = ui::window_toolbar::notice().expect("the stall stands in the bar");
    assert_eq!(shown.text, "Couldn't save yet. Retrying…");
    assert_eq!(node_named(&harness, &shown.text), status);
    assert!(harness.a11y_node_named(&saving).is_none());
    assert!(
        shown.actions.is_empty(),
        "the stall asks by itself before it asks the person"
    );
    assert!(
        sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::SaveAgain)),
        "the stall asks the app to submit the change again"
    );
}

/// A save that gave up stands in the bar of a window that draws it, and the window then asks for
/// no frame: the person saw it, so nothing about it is due any more. A window that kept waking
/// for a notice already seen would redraw every frame it is open.
#[test]
fn a_save_that_gave_up_rests_once_the_window_drew_it() {
    use tilo_process_services::time::testing::with_monotonic_time;
    tilo_ui_base::i18n::I18nManager::init("en-US");
    let (mut app, mut saved_window) = window();
    saved_window.receive();
    let mut harness =
        ui::headless::Driver::new(ui::State::new(), Box::new(saved_window), (900, 700));
    harness.present_in_window_bar();

    let start = tilo_process_services::time::now();
    let after = |by: tilo_process_services::time::Duration| {
        start.checked_add(by).expect("the clock reaches it")
    };
    with_monotonic_time(start, || {
        send(&mut app, &[ToUi::Save(wire::SaveStatus::Saving)]);
        drawn_window(&mut harness).receive();
        harness.relayout();
    });
    // The stall, then giving up: each is the frame its deadline owes.
    for at in [after(ui::SAVE_STALL), after(ui::SAVE_GIVE_UP)] {
        with_monotonic_time(at, || {
            drawn_window(&mut harness).flush();
            harness.relayout();
        });
    }
    let shown = ui::window_toolbar::notice().expect("the save that gave up stands in the bar");
    assert!(
        !shown.actions.is_empty(),
        "the save that gave up asks the person to try again"
    );
    let rest =
        after(ui::SAVE_GIVE_UP.saturating_add(tilo_process_services::time::Duration::from_secs(5)));
    let schedule = with_monotonic_time(rest, || {
        drawn_window(&mut harness).flush();
        harness.relayout();
        harness.frame_schedule()
    });
    assert!(
        !schedule.needs_redraw
            && schedule
                .next_wake_deadline
                .is_none_or(|deadline| deadline > rest),
        "the window drew the save that gave up and asks for no frame about it: {schedule:?}"
    );
}

/// The shell a view draws with no overview and no title its content edits, as Tasks' board does:
/// the runtime puts the view switch in the bar's `actions`, so what reaches the content header is
/// what a person reads the switch from. The title is long, as a project's name is: the bar has
/// more than it can stand, at a desktop's width.
fn bar_shell(actions: Vec<UiNode>) -> Vec<ToUi> {
    let part = |name: &str, children: Vec<UiNode>| {
        let mut node = UiNode::empty(PART, &format!("shell#{name}"));
        node.props.insert("name".to_owned(), Value::text(name));
        node.children = children;
        node
    };
    let places = UiNode::empty(&kind("NavList"), "shell#places");
    let mut board = UiNode::empty(&kind("Board"), "shell#board");
    board.props.insert("name".to_owned(), Value::text("Tasks"));
    let mut shell = UiNode::empty(&kind("NavShell"), "shell");
    shell
        .props
        .insert("content_kind".to_owned(), Value::text("page"));
    shell.props.insert(
        "title".to_owned(),
        Value::text("Everything that happened in the autumn release, and the review after it"),
    );
    shell
        .props
        .insert("sidebar_title".to_owned(), Value::text("Tasks"));
    shell.children.extend([
        part("sidebar", vec![places]),
        part("content", vec![board]),
        part("actions", actions),
    ]);
    let mut target = doc();
    target.id = "1".to_owned();
    target.ty = "test.tasks".to_owned();
    vec![ToUi::Open {
        level: Level::Root,
        target,
        tree: shell,
        front: None,
        capture_protected: false,
    }]
}

/// A button of a view's bar, running `action` on the app's record.
fn bar_button(key: &str, label: &str, role: Option<&str>, action: &str) -> UiNode {
    let mut node = UiNode::empty(&kind("Button"), key);
    node.props.insert("label".to_owned(), Value::text(label));
    if let Some(role) = role {
        node.props.insert("role".to_owned(), Value::text(role));
    }
    node.events.insert(
        "press".to_owned(),
        crate::Event {
            invokes: Some(crate::Invocation {
                resource: "1".to_owned(),
                key: None,
                action: action.to_owned(),
                press: None,
                whole: false,
            }),
            ..crate::Event::default()
        },
    );
    node
}

/// The view switch a type offers, as the runtime draws it: a tab per view, the shown one chosen,
/// and the app's own event reaching it.
fn view_switch() -> UiNode {
    let mut tabs = UiNode::empty(&kind("ViewTabs"), "shell#views");
    tabs.props.insert("label".to_owned(), Value::text("Tasks"));
    tabs.props.insert("selected".to_owned(), Value::Int(1));
    for (index, label) in ["List", "Board", "Threads"].iter().enumerate() {
        let mut segment = UiNode::empty(&kind("Segment"), &format!("shell#views-{index}"));
        segment
            .props
            .insert("label".to_owned(), Value::text(*label));
        tabs.children.push(segment);
    }
    tabs.events.insert(
        "change".to_owned(),
        crate::Event {
            invokes: Some(crate::Invocation {
                resource: "1".to_owned(),
                key: None,
                action: "show".to_owned(),
                press: None,
                whole: false,
            }),
            ..crate::Event::default()
        },
    );
    tabs
}

/// The view switch in the content bar is a tab a person finds by its name, wherever the runtime
/// puts it: a view with no overview and no title it edits stands it in the content header's
/// actions, and a row short of room stands the switch rather than folding it away.
#[test]
fn a_views_switch_in_the_content_bar_is_named_and_activates() {
    let page = bar_shell(vec![
        bar_button("shell#new", "New task", Some("primary"), "new"),
        view_switch(),
        bar_button("shell#clear", "Clear done", None, "clear"),
    ]);
    let (mut app, mut window) = window();
    send(&mut app, &page);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 800));
    harness.relayout();
    let threads = node_named(&harness, "Threads");
    harness
        .perform_a11y_action(threads, &tilo_ui_base::a11y::Action::Activate)
        .expect("the tab is in the frame");
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app).iter().any(|message| matches!(
            message,
            ToApp::Invoke { address, .. } if address.action == "show"
        ) || matches!(
            message,
            ToApp::Fire { key, event, .. } if key == "shell#views" && event == "change"
        )),
        "choosing the tab reaches the app that shows the view"
    );
}

/// A command the row could not fit waits in its "…" and is still a control by name: a person
/// reading the window, a screen reader and a walk find it there, and pressing it runs it.
#[test]
fn a_bar_action_behind_more_is_named_and_runs() {
    let page = bar_shell(vec![
        bar_button("shell#new", "New task", Some("primary"), "new"),
        view_switch(),
        bar_button("shell#clear", "Clear done", None, "clear"),
        bar_button("shell#help", "Help", None, "help"),
    ]);
    let (mut app, mut window) = window();
    send(&mut app, &page);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 800));
    harness.relayout();
    // Nothing of it stands in the row: it is behind the bar's own "…".
    let offered: Vec<String> = harness
        .controls()
        .into_iter()
        .filter(|control| control.verbs.iter().any(|verb| verb == "activate"))
        .filter_map(|control| control.name)
        .collect();
    assert!(
        offered.iter().any(|name| name == "Help"),
        "a walk names the row behind More: {offered:?}"
    );
    let help = node_named(&harness, "Help");
    harness
        .perform_a11y_action(help, &tilo_ui_base::a11y::Action::Activate)
        .expect("the row is in the frame");
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app).iter().any(|message| matches!(
            message,
            ToApp::Invoke { address, .. } if address.action == "help"
        ) || matches!(
            message,
            ToApp::Fire { key, event, .. } if key == "shell#help" && event == "press"
        )),
        "pressing the row behind More runs what it says"
    );
}

/// The window's search is in the bar with the app's own actions, and a row short of room keeps
/// it named behind the bar's "…" as it names its buttons there: the window that searches is
/// found by name wherever it stands.
#[test]
fn a_bar_search_is_named_behind_more() {
    let search = UiNode::empty(&kind("SearchButton"), "shell#search");
    let page = bar_shell(vec![
        bar_button("shell#new", "New task", Some("primary"), "new"),
        view_switch(),
        search,
    ]);
    let (mut app, mut window) = window();
    send(&mut app, &page);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 800));
    harness.relayout();
    let offered: Vec<String> = harness
        .controls()
        .into_iter()
        .filter(|control| control.verbs.iter().any(|verb| verb == "activate"))
        .filter_map(|control| control.name)
        .collect();
    assert!(
        offered.iter().any(|name| name == "Search"),
        "a walk names the window's search: {offered:?}"
    );
    let name = node_named(&harness, "Search");
    harness
        .perform_a11y_action(name, &tilo_ui_base::a11y::Action::Activate)
        .expect("the search is in the frame");
}

/// A presented view that names a view for the room: the window answers the host's questions about
/// the room's window for it, wherever in the page it stands, draws the room's view there, and
/// closing the room's window ends the presentation as the app's own way out does.
#[test]
fn the_window_passes_the_rooms_window_on_to_the_presented_view_inside_it() {
    use tilo_ui_base::fullscreen::{AudiencePresentationRequest, FullscreenTarget};
    use tilo_ui_base::widget::AudiencePresentationProvider;

    let text = |key: &str, value: &str| {
        let mut node = UiNode::empty("ui.Text", key);
        node.props.insert("value".to_owned(), Value::text(value));
        node
    };
    let part = |name: &str, child: UiNode| {
        let mut node = UiNode::empty("part", &format!("show~{name}"));
        node.props.insert("name".to_owned(), Value::text(name));
        node.children.push(child);
        node
    };
    let mut show = UiNode::empty("ui.Fullscreen", "show");
    show.props.insert("showing".to_owned(), Value::Bool(true));
    show.events
        .insert("exit".to_owned(), wire::Event::default());
    show.children
        .push(part("body", text("notes", "Speaker notes")));
    show.children
        .push(part("audience", text("slide", "The slide")));
    let mut page = UiNode::empty("stack", "page");
    page.children.push(show);
    let (mut app, mut harness) = drawn(&[ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: page,
        front: None,
        capture_protected: false,
    }]);
    let window = drawn_window(&mut harness);
    assert_eq!(
        window.audience_presentation_request(),
        Some(AudiencePresentationRequest::new(FullscreenTarget::Largest)),
        "the presented view asks the host for the room's window"
    );
    window.on_audience_presentation_changed(true);

    let theme = tilo_ui_base::Theme::dark();
    let rect = ui::kurbo::Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let mut scene = tilo_ui_base::widget::Scene::new();
    let drawn = tilo_ui_base::text_render::with_layout_renderer(&theme, |text| {
        window.draw_audience_presentation(
            &mut scene,
            ui::kurbo::Affine::IDENTITY,
            text,
            &theme,
            rect,
        )
    });
    assert!(drawn, "the room's window shows the room's view");

    sent(&mut app);
    window.on_audience_presentation_closed();
    window.flush();
    assert!(
        fired(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Fire { key, event, .. } if key == "show" && event == "exit")),
        "closing the room's window ends the presentation"
    );
}

/// A field a view declares in a modal's body, under the key its widget is found by.
fn modal_field(key: &str, placeholder: &str) -> UiNode {
    let mut field = UiNode::empty("ui.TextInput", key);
    field
        .props
        .insert("placeholder".to_owned(), Value::text(placeholder));
    field
}

/// The new-connection sheet a view declares: a title, an answer and a cancel, and a body part
/// holding `fields` one under the next.
fn connection_sheet(open: bool, fields: Vec<UiNode>) -> UiNode {
    let mut form = UiNode::empty("stack", "form");
    form.children = fields;
    let mut body = UiNode::empty(PART, "body");
    body.props.insert("name".to_owned(), Value::text("body"));
    body.children.push(form);
    let mut sheet = UiNode::empty("ui.ModalDialog", "sheet");
    sheet
        .props
        .insert("title".to_owned(), Value::text("New connection"));
    sheet.props.insert("open".to_owned(), Value::Bool(open));
    sheet
        .props
        .insert("primary".to_owned(), Value::text("Add connection"));
    sheet
        .props
        .insert("secondary".to_owned(), Value::text("Cancel"));
    sheet.children.push(body);
    sheet
}

/// The window's shell, with `body` as the stack its content shows.
fn shell_showing(body: UiNode) -> UiNode {
    let mut content = UiNode::empty(PART, "content");
    content
        .props
        .insert("name".to_owned(), Value::text("content"));
    content.children.push(body);
    let mut shell = UiNode::empty("ui.NavShell", "window");
    shell
        .props
        .insert("title".to_owned(), Value::text("Database"));
    shell.children.push(content);
    shell
}

#[test]
fn a_sheet_beside_the_shell_shows_initial_and_updated_field_values() {
    let mut tree = UiNode::empty("fragment", "root");
    tree.children
        .push(shell_showing(UiNode::empty("stack", "page")));
    tree.children.push(connection_sheet(
        true,
        vec![named_field("name", "Connection name")],
    ));
    let name = |value: &str| ToUi::Bound {
        level: Level::Root,
        key: "name".to_owned(),
        value: Value::text(value),
        acked: 0,
    };
    let (mut app, mut harness) = drawn(&[
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree,
            front: None,
            capture_protected: false,
        },
        name("Studio"),
    ]);
    assert_eq!(field_text(&harness, "Connection name"), "Studio");
    send(&mut app, &[name("Garden")]);
    assert!(window_of(&mut harness).receive());
    let _ = harness.poll_frame();
    assert_eq!(field_text(&harness, "Connection name"), "Garden");
}

#[test]
fn typing_a_note_survives_enabling_save_and_switching_the_theme() {
    let rich = |text: &str| {
        Value::Rich(wire::rich::RichText {
            blocks: vec![wire::rich::Block {
                kind: "paragraph".to_owned(),
                text: text.to_owned(),
                ..wire::rich::Block::default()
            }],
            ..wire::rich::RichText::default()
        })
    };
    let mut field = UiNode::empty("ui.RichInput", "note");
    field.binding = Some(crate::Binding {
        field: None,
        kind: None,
        name: "Note".to_owned(),
    });
    field.props.insert("bind".to_owned(), Value::text("value"));
    field
        .props
        .insert("placeholder".to_owned(), Value::text("Note"));
    let mut sheet = connection_sheet(true, vec![field]);
    sheet
        .props
        .insert("primary_enabled".to_owned(), Value::Bool(false));
    let mut tree = UiNode::empty("fragment", "root");
    tree.children
        .push(shell_showing(UiNode::empty("stack", "page")));
    tree.children.push(sheet);
    let echo = |text, acked| ToUi::Bound {
        level: Level::Root,
        key: "note".to_owned(),
        value: rich(text),
        acked,
    };
    let (mut app, mut harness) = drawn(&[
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree,
            front: None,
            capture_protected: false,
        },
        echo("", 0),
    ]);
    harness.click_named("note").unwrap();
    harness.type_text("Kee");
    drawn_window(&mut harness).flush();
    send(
        &mut app,
        &[
            echo("K", 1),
            ToUi::Patch {
                level: Level::Root,
                patches: vec![wire::Patch::SetProp {
                    path: vec!["sheet".to_owned()],
                    name: "primary_enabled".to_owned(),
                    value: Some(Value::Bool(true)),
                }],
            },
        ],
    );
    drawn_window(&mut harness).receive();
    // The host can rebuild to locate a control between frames, before painting.
    harness.app_mut().rebuild_structure();
    harness.type_text("p");
    harness.set_theme(ui::Theme::dark());
    // Rebuild before the input method commit reaches the end of the turn.
    harness.commit_text(" th");
    drawn_window(&mut harness).compose();
    harness.relayout();
    harness.type_text("is");
    harness.set_theme(ui::Theme::light());
    drawn_window(&mut harness).flush();
    send(&mut app, &[echo("Keep", 4)]);
    drawn_window(&mut harness).receive();
    harness.relayout();
    assert_eq!(shown_value(&harness, "Note").as_deref(), Some("Keep this"));
}

/// The sheet's card as the window drew it.
fn sheet_card(harness: &ui::headless::Driver) -> ui::kurbo::Rect {
    let composition = harness.composition();
    let mut pending: Vec<&ui::composition::Composed> = std::iter::once(&composition.root)
        .chain(&composition.layers)
        .collect();
    while let Some(node) = pending.pop() {
        if node.widget == "ModalDialog" {
            let [x, y, width, height] = node.rect;
            return ui::kurbo::Rect::new(x, y, x + width, y + height);
        }
        pending.extend(&node.children);
    }
    panic!("the window drew no sheet");
}

/// Each field of `keys` stands inside the sheet's card, not past its bottom edge: the sheet is
/// tall enough to hold the body its part declares.
fn assert_fields_in_sheet(harness: &ui::headless::Driver, keys: &[&str]) {
    let sheet = sheet_card(harness);
    let rects = crate::window::widget_rects(
        harness
            .root_widget()
            .as_any()
            .and_then(|any| any.downcast_ref::<AppWindow>())
            .expect("the window")
            .body
            .as_ref(),
    );
    for key in keys {
        let field = rects
            .get(*key)
            .copied()
            .unwrap_or_else(|| panic!("the {key} field is laid out"));
        assert!(
            field.height() > 0.0,
            "the {key} field is laid out at a size: {field:?}"
        );
        assert!(
            sheet.contains(field.origin())
                && sheet.contains(ui::kurbo::Point::new(field.x1 - 0.5, field.y1 - 0.5)),
            "the {key} field {field:?} stands inside the sheet {sheet:?}"
        );
    }
}

/// A modal a view declares with a named body part draws what the body holds, and its sheet is
/// tall enough to hold it: the fields stand inside the sheet the person reads, not past its
/// bottom edge.
#[test]
fn a_declared_modals_sheet_holds_the_body_its_part_declares() {
    let sheet = connection_sheet(
        true,
        vec![
            modal_field("name", "Connection name"),
            modal_field("engine", "SQLite"),
            modal_field("host", "localhost"),
            modal_field("database", "database"),
        ],
    );
    let mut body = UiNode::empty("stack", "body~stack");
    body.children.push(sheet);
    let (_app, harness) = drawn(&[ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: shell_showing(body),
        front: None,
        capture_protected: false,
    }]);
    assert_fields_in_sheet(&harness, &["name", "engine", "host", "database"]);
}

/// Opening a declared modal the view already holds — its `open` prop becoming true on the tree
/// the window built closed — draws the body its part holds, sized into the sheet.
#[test]
fn a_declared_modal_opened_by_its_prop_holds_its_body() {
    let sheet = connection_sheet(
        false,
        vec![
            modal_field("name", "Connection name"),
            modal_field("engine", "SQLite"),
            modal_field("host", "localhost"),
        ],
    );
    let mut body = UiNode::empty("stack", "body~stack");
    body.children.push(sheet);
    let (mut app, mut harness) = drawn(&[ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: shell_showing(body),
        front: None,
        capture_protected: false,
    }]);
    send(
        &mut app,
        &[ToUi::Patch {
            level: Level::Root,
            patches: vec![tilo_render_protocol::patch::Patch::SetProp {
                path: vec![
                    "content".to_owned(),
                    "body~stack".to_owned(),
                    "sheet".to_owned(),
                ],
                name: "open".to_owned(),
                value: Some(Value::Bool(true)),
            }],
        }],
    );
    assert!(
        window_of(&mut harness).receive(),
        "the window takes the sheet opening"
    );
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    assert!(
        window_of(&mut harness).failed().is_none(),
        "the window took what it built"
    );
    assert_fields_in_sheet(&harness, &["name", "engine", "host"]);
}

/// A press that puts a modal into a window laid out before it — the new-connection form arriving
/// after "New connection" is pressed — draws the body its part holds, sized into the sheet.
#[test]
fn a_declared_modal_inserted_by_a_press_holds_its_body() {
    let mut state = UiNode::empty("ui.EmptyState", "none");
    state
        .props
        .insert("title".to_owned(), Value::text("No connections yet"));
    let mut body = UiNode::empty("stack", "body~stack");
    body.children.push(state);
    let (mut app, mut harness) = drawn(&[ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: shell_showing(body),
        front: None,
        capture_protected: false,
    }]);
    send(
        &mut app,
        &[ToUi::Patch {
            level: Level::Root,
            patches: vec![tilo_render_protocol::patch::Patch::Insert {
                parent: vec!["content".to_owned(), "body~stack".to_owned()],
                index: 1,
                node: connection_sheet(
                    true,
                    vec![
                        modal_field("name", "Connection name"),
                        modal_field("engine", "SQLite"),
                        modal_field("host", "localhost"),
                    ],
                ),
            }],
        }],
    );
    assert!(
        window_of(&mut harness).receive(),
        "the window takes the sheet"
    );
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    assert!(
        window_of(&mut harness).failed().is_none(),
        "the window took what it built"
    );
    assert_fields_in_sheet(&harness, &["name", "engine", "host"]);
}

/// A row a patch brought into the window is pressed by assistive technology: the node an
/// `Insert` brought resolves to the row's own event, as one the window opened with does.
#[test]
fn a_row_an_insert_patch_brought_is_pressed_by_assistive_technology() {
    let mut state = UiNode::empty("ui.EmptyState", "none");
    state
        .props
        .insert("title".to_owned(), Value::text("No steps yet"));
    let mut body = UiNode::empty("stack", "body~stack");
    body.children.push(state);
    let (mut app, mut harness) = drawn(&[ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: shell_showing(body),
        front: None,
        capture_protected: false,
    }]);
    // The sheet a press adds: its rows run the app's action on `activate`.
    let mut row = UiNode::empty(&kind("ListRow"), "sheet#if");
    row.props.insert("title".to_owned(), Value::text("If"));
    row.events.insert(
        "activate".to_owned(),
        crate::Event {
            invokes: Some(crate::Invocation {
                resource: "doc".to_owned(),
                key: None,
                action: "add_step".to_owned(),
                press: None,
                whole: false,
            }),
            ..crate::Event::default()
        },
    );
    let mut column = UiNode::empty("stack", "sheet~rows");
    column.children.push(row);
    let mut body = UiNode::empty(PART, "body");
    body.props.insert("name".to_owned(), Value::text("body"));
    body.children.push(column);
    let mut sheet = UiNode::empty(&kind("ModalDialog"), "sheet");
    sheet
        .props
        .insert("title".to_owned(), Value::text("Add a step"));
    sheet.props.insert("open".to_owned(), Value::Bool(true));
    sheet.children.push(body);
    send(
        &mut app,
        &[ToUi::Patch {
            level: Level::Root,
            patches: vec![tilo_render_protocol::patch::Patch::Insert {
                parent: vec!["content".to_owned(), "body~stack".to_owned()],
                index: 1,
                node: sheet,
            }],
        }],
    );
    assert!(
        window_of(&mut harness).receive(),
        "the window takes the sheet"
    );
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    // The row stands drawn; an assistive technology presses it.
    let target = node_named(&harness, "If");
    harness
        .perform_a11y_action(target, &tilo_ui_base::a11y::Action::Activate)
        .expect("the row a press brought presses");
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert!(
        told.iter().any(|message| match message {
            ToApp::Invoke { address, .. } => address.action == "add_step",
            ToApp::Fire { key, event, .. } => key == "sheet#if" && event == "activate",
            _ => false,
        }),
        "the row an insert brought runs its action: {told:?}"
    );
}

/// A window shorter than the sheet's own chrome still measures the body its part holds: the
/// room estimate has no answer there, and the body is not taken away for it.
#[test]
fn a_declared_modal_in_a_short_window_keeps_its_body() {
    let sheet = connection_sheet(
        true,
        vec![
            modal_field("name", "Connection name"),
            modal_field("engine", "SQLite"),
        ],
    );
    let mut body = UiNode::empty("stack", "body~stack");
    body.children.push(sheet);
    let (mut app, mut window) = window();
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: shell_showing(body),
            front: None,
            capture_protected: false,
        }],
    );
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (480, 140));
    harness.relayout();
    let window = drawn_window(&mut harness);
    let fields = crate::window::widget_rects(window.body.as_ref());
    for key in ["name", "engine"] {
        let field = fields.get(key).copied().expect("the field is laid out");
        assert!(
            field.height() > 0.0,
            "the {key} field keeps its height in a window too short for the sheet: {field:?}"
        );
    }
}

/// A filling panel whose body scroll holds a group heading that reports its toggle, standing over
/// a page in the same layers, as the shell's notification centre stands over its desktop.
fn centre_over_a_page() -> Vec<ToUi> {
    let mut heading = UiNode::empty(&kind("DisclosureRow"), "group");
    heading
        .props
        .insert("title".to_owned(), Value::text("Fieldwork"));
    heading
        .props
        .insert("expanded".to_owned(), Value::Bool(false));
    heading
        .events
        .insert("toggle".to_owned(), wire::Event::default());
    let mut said = UiNode::empty(&kind("Text"), "group~line");
    said.props
        .insert("value".to_owned(), Value::text("Three threads filed"));
    heading.children.push(said);
    let mut rows = UiNode::empty("stack", "centre#rows");
    rows.children.push(heading);
    let mut panel = UiNode::empty(&kind("FloatingPanel"), "centre");
    panel
        .props
        .insert("fill_height".to_owned(), Value::Bool(true));
    panel.props.insert("width".to_owned(), Value::Float(360.0));
    panel
        .props
        .insert("height.dp".to_owned(), Value::Float(360.0));
    panel
        .events
        .insert("dismiss".to_owned(), wire::Event::default());
    panel.children.push(rows);
    let mut desktop = UiNode::empty("stack", "desktop");
    desktop.props.insert("fill".to_owned(), Value::Int(1));
    for index in 0..40 {
        let mut line = UiNode::empty(&kind("Text"), &format!("desktop~line{index}"));
        line.props
            .insert("value".to_owned(), Value::text("The desktop stands behind"));
        desktop.children.push(line);
    }
    let mut layers = UiNode::empty("layers", "shell");
    layers.props.insert("fill".to_owned(), Value::Int(1));
    layers.children = vec![desktop, panel];
    vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: layers,
        front: None,
        capture_protected: false,
    }]
}

/// A widget's box, by the name it gives itself, in the tree the window built.
fn laid_rect(harness: &ui::headless::Driver, name: &str) -> Option<ui::vello::kurbo::Rect> {
    fn walk(
        widget: &dyn tilo_ui_base::widget::Widget,
        name: &str,
        out: &mut Option<ui::vello::kurbo::Rect>,
    ) {
        if widget.name() == name {
            *out = Some(widget.get_rect());
        }
        widget.for_each_child(&mut |child| walk(child, name, out));
    }
    let mut found = None;
    walk(harness.root_widget(), name, &mut found);
    found
}

/// A press on a heading a view declares inside a filling panel's body scroll reaches it: the row
/// is reported open, and the press is not taken as one off the panel.
#[test]
fn a_press_on_a_row_a_view_declares_in_a_filling_panel_reports_its_toggle() {
    let (mut app, mut window) = window();
    send(&mut app, &centre_over_a_page());
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (400, 620));
    for _ in 0..8 {
        drawn_window(&mut harness).flush();
        harness.recompose().expect("a frame");
        if laid_rect(&harness, "DisclosureRow").is_some() {
            break;
        }
    }
    drawn_window(&mut harness).flush();
    harness.recompose().expect("a frame");
    assert!(
        window_of(&mut harness).failed().is_none(),
        "the window took the page: {:?}",
        window_of(&mut harness).failed()
    );
    let row = laid_rect(&harness, "DisclosureRow").expect("the heading is laid out");
    harness.click_at(row.x0 + 40.0, row.y0 + 24.0);
    drawn_window(&mut harness).flush();
    let toggles: Vec<Option<Value>> = fired(&mut app)
        .into_iter()
        .filter_map(|message| match message {
            ToApp::Fire { event, value, .. } if event == "toggle" => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(
        toggles,
        vec![Some(Value::Bool(true))],
        "the press reaches the heading and opens it: {toggles:?}"
    );
}

/// What the person types into a field they clicked after a press the app has not answered is
/// that field's at once: the field stands in the window, so their words are the app's before the
/// next press they make answers them.
#[test]
fn typing_after_the_person_clicked_a_field_is_sent_before_the_next_press() {
    use wire::Event;
    let field = |key: &str| {
        let mut control = UiNode::empty("ui.TextInput", key);
        control.binding = Some(crate::Binding {
            field: Some(("doc/notes:a".to_owned(), "value".to_owned())),
            kind: Some("notes.Note".to_owned()),
            name: "Field".to_owned(),
        });
        control
            .props
            .insert("bind".to_owned(), Value::text("value"));
        control
    };
    let button = |key: &str, label: &str| {
        let mut node = UiNode::empty("ui.Button", key);
        node.props.insert("label".to_owned(), Value::text(label));
        node.events.insert("press".to_owned(), Event::default());
        node
    };
    let mut page = UiNode::empty("stack", "page");
    page.children.push(button("open", "Edit"));
    page.children.push(field("composer"));
    page.children.push(field("editor"));
    page.children.push(button("save", "Save"));
    let (mut app, mut harness) = drawn(&[
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: page,
            front: None,
            capture_protected: false,
        },
        ToUi::Bound {
            level: Level::Root,
            key: "composer".to_owned(),
            value: Value::text("hello"),
            acked: 0,
        },
        ToUi::Bound {
            level: Level::Root,
            key: "editor".to_owned(),
            value: Value::text("plan"),
            acked: 0,
        },
    ]);
    harness.click_named("composer").expect("the composer");
    harness.relayout();
    // The person presses a control the app has not answered yet, then puts the keyboard in the
    // editor and types there.
    harness.click_named("open").expect("the press stands");
    harness.click_named("editor").expect("the editor stands");
    harness.relayout();
    harness.type_text("X");
    // The press they make next answers the words they had typed when they made it, even before
    // the app answered the press before it.
    harness.click_named("save").expect("Save stands");
    drawn_window(&mut harness).flush();
    let heard = sent(&mut app);
    let typed_at = heard.iter().position(|message| {
        matches!(
            message,
            ToApp::Splice { key, insert, .. } if key == "editor" && insert == "X"
        )
    });
    let save_at = heard
        .iter()
        .position(|message| matches!(message, ToApp::Fire { key, .. } if key == "save"));
    assert!(
        typed_at.is_some_and(|at| save_at.is_some_and(|save| at < save)),
        "the editor's words stand before the press that answers them: {heard:?}"
    );
}

/// A page another app's window presents says its saves there, and none in a bar of its own: the
/// window it stands in has one save status, and that is the one the person sees.
#[test]
fn a_page_that_reports_its_saves_says_none_in_its_own_bar() {
    let (mut app, mut window) = window();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let into = std::rc::Rc::clone(&seen);
    window.report_saves_to(std::rc::Rc::new(move |state| {
        into.borrow_mut().push(state);
    }));
    send(
        &mut app,
        &[
            ToUi::Save(wire::SaveStatus::Saving),
            ToUi::Save(wire::SaveStatus::Saved),
        ],
    );
    window.receive();
    assert_eq!(
        *seen.borrow(),
        [ui::SaveState::Saving, ui::SaveState::Saved],
        "the page reports each status to the window it stands in"
    );
    assert_eq!(
        window.save.state(),
        None,
        "the page says no save of its own in a bar"
    );
}

/// A save is about the page the window shows. A page opening starts with none under way, so a
/// save left over from the page before it cannot turn into "Not saved" while the person reads
/// the new one — the chip a window showed before its app had saved anything here.
#[test]
fn a_page_opens_with_no_save_under_way_from_the_page_before_it() {
    tilo_ui_base::i18n::I18nManager::init("en-US");
    ui::window_toolbar::notify(None);
    let (mut app, mut window) = window();
    let t0 = tilo_process_services::time::now();
    let after = |secs| {
        t0.checked_add(tilo_process_services::time::Duration::from_secs(secs))
            .expect("a time after the stall")
    };
    send(&mut app, &[ToUi::Save(wire::SaveStatus::Saving)]);
    window.receive();
    window.save.advance(after(21));
    assert_eq!(
        window.save.notice().map(|notice| notice.text).as_deref(),
        Some("Not saved"),
        "a save left under way becomes a chip"
    );

    let tree = UiNode::empty("stack", "page");
    send(
        &mut app,
        &[ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree,
            front: None,
            capture_protected: false,
        }],
    );
    window.receive();
    window.save.advance(after(41));
    assert_eq!(
        window.save.notice(),
        None,
        "the page that opened has no save under way"
    );
}

/// The window a driver lays out, to tell it a frame could not settle.
fn laid_out(harness: &mut ui::headless::Driver) -> &mut AppWindow {
    harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<AppWindow>())
        .expect("the window")
}

#[cfg(unix)]
#[test]
fn a_disconnected_window_offers_no_retry_on_a_dead_connection() {
    use tilo_render_protocol::channel::Channel;
    use tilo_render_protocol::patch::unix::ChannelTransport;

    crate::i18n::ensure();
    let (app, end) = Channel::pair().unwrap();
    let mut window = AppWindow::new(Box::new(ChannelTransport::new(end).unwrap()), Vec::new());
    drop(app);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 700));
    harness.relayout();
    let words = ui::a11y::texts(harness.root_widget());
    assert!(
        words.iter().any(|text| text.contains("open the app again")),
        "{words:?}"
    );
    assert!(!words.iter().any(|text| text.contains("Try again")));
}

#[test]
fn a_page_that_cannot_settle_shows_the_error_state_and_settles() {
    crate::i18n::ensure();
    let (mut app, mut window) = window();
    send(&mut app, &titled_page());
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 700));
    harness.relayout();
    // The host could not lay the tree out: the window says so rather than leaving the frame
    // before it, and says it once however often the same failure comes.
    assert!(laid_out(&mut harness).layout_failed("the tree would not settle"));
    harness.relayout();
    assert_eq!(harness.take_skip_report(), None, "the error state settles");
    let words = ui::a11y::texts(harness.root_widget());
    assert!(
        words.iter().any(|text| text.contains("couldn't be shown")),
        "the window says its page could not be shown: {words:?}"
    );
    assert!(!laid_out(&mut harness).layout_failed("the tree would not settle"));
    harness.relayout();
    assert_eq!(
        harness.take_skip_report(),
        None,
        "the same failure asks no new frame"
    );
    // Try again builds the app's last view again: the window answers it on its next flush.
    let again = laid_out(&mut harness);
    again.try_again.set(true);
    again.flush();
    harness.relayout();
    assert_eq!(harness.take_skip_report(), None, "the page builds again");
    let words = ui::a11y::texts(harness.root_widget());
    assert!(
        !words.iter().any(|text| text.contains("couldn't be shown")),
        "the page stands where the error state was: {words:?}"
    );
}

/// A command the person picked at the window is signed as the call it makes with what they
/// picked; the same call made while the window handled no press of theirs goes out unsigned,
/// never as a press of the person's.
#[test]
fn only_a_command_the_person_picked_is_signed_as_their_press() {
    use tilo_actions::remote::press_arguments::{PressArguments, PressSlot};
    let address = tilo_actions::ActionAddress::new("tl:so.tilo.tasks:root", "move");
    let invoke = |by| ToApp::Invoke {
        address: address.clone(),
        argument: Some(format!(
            "{}{}",
            tilo_actions::ARGUMENTS_JSON_PREFIX,
            serde_json::json!({"to": "done"})
        )),
        by,
    };
    let acts = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let held = std::rc::Rc::clone(&acts);
    let mut sign: Box<super::PressSigner> = Box::new(move |act| {
        held.borrow_mut().push(act.clone());
        Some((b"signed".to_vec(), "ada".to_owned()))
    });
    let picked = |message: &ToApp| match message {
        ToApp::Invoke {
            address, argument, ..
        } => Some((
            serde_json::to_value(
                PressArguments::given(
                    address.clone(),
                    &tilo_actions::remote::InvokeArgument::from_slot(argument.as_deref()),
                )
                .expect("a command's arguments name its parameters"),
            )
            .expect("a call reads as JSON"),
            std::collections::BTreeMap::new(),
        )),
        _ => None,
    };
    let sent = super::signed_presses(
        vec![invoke(wire::InvokedBy::Pressed(9))],
        &mut *sign,
        &picked,
    );
    assert_eq!(
        sent.len(),
        3,
        "the pick goes out served under its act: {sent:?}"
    );
    let act = acts.borrow()[0].clone();
    let press: PressArguments =
        serde_json::from_value(act["press"].clone()).expect("the act signs the call");
    assert_eq!(press.address, address);
    assert_eq!(
        press.slots,
        vec![("to".to_owned(), PressSlot::Fixed(serde_json::json!("done")))],
        "the call is what the person picked"
    );
    let sent = super::signed_presses(vec![invoke(wire::InvokedBy::Unproven)], &mut *sign, &picked);
    assert_eq!(
        sent,
        vec![invoke(wire::InvokedBy::Unproven)],
        "a call no press of the person's made goes out as it came, with no act of theirs"
    );
    assert_eq!(acts.borrow().len(), 1, "nothing was signed for it");
}

/// A page with a title field and a control whose action asks for its arguments, as a person's
/// press of it runs.
fn page_with_a_question() -> Vec<ToUi> {
    let mut title = UiNode::empty("ui.TextInput", "title");
    title.binding = Some(crate::Binding {
        field: Some(("doc/notes:a".to_owned(), "title".to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: "Title".to_owned(),
    });
    let mut button = UiNode::empty("ui.Button", "edit-tags");
    button
        .props
        .insert("label".to_owned(), Value::text("Edit tags"));
    button
        .events
        .insert("press".to_owned(), wire::Event::default());
    let mut page = UiNode::empty("stack", "page");
    page.children.push(title);
    page.children.push(button);
    vec![
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: page,
            front: None,
            capture_protected: false,
        },
        ToUi::Bound {
            level: Level::Root,
            key: "title".to_owned(),
            value: Value::text("Q3"),
            acked: 0,
        },
    ]
}

/// The question a press raises, as the app sends it: one field, `form~tags`, that takes the
/// keyboard.
fn asked_form() -> wire::Form {
    wire::Form {
        id: 9,
        title: "Edit tags…".to_owned(),
        submit: "Edit tags".to_owned(),
        destructive: false,
        ready: true,
        error: None,
        from: None,
        fields: vec![("form~tags".to_owned(), String::new())],
        short: false,
        answers: Vec::new(),
        confirm: true,
        press: None,
        tree: UiNode {
            kind: "form".to_owned(),
            key: crate::form::KEY.to_owned(),
            props: BTreeMap::new(),
            binding: None,
            events: BTreeMap::new(),
            anchor: None,
            children: vec![UiNode::empty("ui.TextInput", "form~tags")],
        },
    }
}

#[test]
fn enter_while_a_form_validates_waits_for_the_whole_word() {
    for (valid, more_typing) in [(true, false), (false, false), (true, true)] {
        let mut form = asked_form();
        form.ready = false;
        let mut page = page_with_a_question();
        page.push(ToUi::Form(Some(Box::new(form.clone()))));
        let (mut app, mut harness) = drawn(&page);
        for _ in 0..4 {
            let _ = harness.poll_frame();
        }
        harness.type_text("travel");
        drawn_window(&mut harness).flush();
        harness.key("Enter");
        drawn_window(&mut harness).flush();
        let messages = sent(&mut app);
        assert!(
            messages
                .iter()
                .any(|m| matches!(m, ToApp::FormEdit { text, .. } if text == "travel")),
            "{messages:?}"
        );
        let submitted = |m: &ToApp| matches!(m, ToApp::FormSubmit { form: 9 });
        assert!(!messages.iter().any(submitted));
        if more_typing {
            harness.type_text("s");
            drawn_window(&mut harness).flush();
        }
        for (value, ready, expected) in [
            ("tra", true, false),
            (
                if more_typing { "travels" } else { "travel" },
                valid,
                valid && !more_typing,
            ),
            ("travel", true, false),
        ] {
            form.fields[0].1 = value.to_owned();
            form.ready = ready;
            send(&mut app, &[ToUi::Form(Some(Box::new(form.clone())))]);
            drawn_window(&mut harness).receive();
            drawn_window(&mut harness).flush();
            let heard = sent(&mut app);
            assert_eq!(
                heard.iter().filter(|m| submitted(m)).count(),
                usize::from(expected),
                "{value}, {valid}, {more_typing}: {heard:?}"
            );
        }
    }
}

/// A question a press raises takes the keyboard in its field: the keys typed after the press,
/// before the app answered it, are that field's, never the field the keyboard was in.
#[test]
fn typing_right_after_a_press_that_asks_a_question_lands_in_its_field() {
    let (mut app, mut harness) = drawn(&page_with_a_question());
    harness
        .click_named("edit-tags")
        .expect("the control that asks stands");
    drawn_window(&mut harness).flush();
    assert!(
        sent(&mut app)
            .iter()
            .any(|message| matches!(message, ToApp::Fire { key, .. } if key == "edit-tags")),
        "the press goes to the app at once"
    );
    // The person types at once, before the app answers: the keys wait for the press.
    harness.type_text("k8s");
    // The app answers with the question it raised and runs the press.
    send(
        &mut app,
        &[
            ToUi::Form(Some(Box::new(asked_form()))),
            ToUi::Took { fired: 1 },
        ],
    );
    drawn_window(&mut harness).receive();
    // The question's field takes the keyboard in the frame that lays it out.
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    harness.send(&ui::synthetic_input::cursor_moved(1.0, 1.0));
    drawn_window(&mut harness).flush();
    let heard = sent(&mut app);
    assert!(
        heard.iter().any(|message| matches!(
            message,
            ToApp::FormEdit { form: 9, field, text } if field == "form~tags" && text == "k8s"
        )),
        "the keys typed after the press are the question's field's: {heard:?}"
    );
}

/// Typing with no press waiting on the app is the field's at once: nothing holds it for a focus
/// move that is not coming.
#[test]
fn a_key_typed_with_no_press_waiting_goes_at_once() {
    let (mut app, mut harness) = drawn(&titled_page());
    harness.click_named("title").expect("the title stands");
    drawn_window(&mut harness).flush();
    sent(&mut app);
    // No press is waiting on the app: the key is the field's in the same turn.
    harness.type_text("Q");
    drawn_window(&mut harness).flush();
    let heard = sent(&mut app);
    assert!(
        heard.iter().any(|message| matches!(
            message,
            ToApp::Splice { insert, .. } | ToApp::Edit { text: insert, .. }
                if insert.contains('Q')
        )),
        "a key with no press waiting goes at once: {heard:?}"
    );
}

/// A page of `target` at `level` with an entry nothing binds ("Add a subtask", whose words make
/// a record only once typed) and a field of an action's form over it, which belongs to no page.
fn drafting_page(level: Level, target: ResourceRef) -> Vec<ToUi> {
    let mut entry = UiNode::empty("ui.TextInput", "entry");
    entry
        .props
        .insert("placeholder".to_owned(), Value::text("Add a subtask"));
    let mut form = UiNode::empty("ui.TextInput", "form~tags");
    form.props
        .insert("placeholder".to_owned(), Value::text("Tags"));
    let mut page = UiNode::empty("stack", "page");
    page.children.push(entry);
    page.children.push(form);
    vec![ToUi::Open {
        level,
        target,
        tree: page,
        front: None,
        capture_protected: false,
    }]
}

/// Type `text` into the field whose key is `key`, as the person does: a click into it, then the
/// keys.
fn type_into(harness: &mut ui::headless::Driver, key: &str, text: &str) {
    harness
        .click_named(key)
        .unwrap_or_else(|error| panic!("{key} is drawn: {error}"));
    harness.relayout();
    harness.type_text(text);
    drawn_window(harness).flush();
    harness.relayout();
}

/// Open `page` in the window `harness` draws, as the app sends it.
fn open_page(app: &mut local::End, harness: &mut ui::headless::Driver, page: &[ToUi]) {
    send(app, page);
    drawn_window(harness).receive();
    harness.relayout();
}

#[test]
fn a_begun_entry_clears_only_after_its_blur_and_save_land() {
    for refused in [false, true] {
        let mut page = drafting_page(Level::Root, note("a"));
        let ToUi::Open { tree, .. } = &mut page[0] else {
            panic!("drafting_page must open the entry")
        };
        for event in ["begin", "blur"] {
            tree.children[0]
                .events
                .insert(event.to_owned(), wire::Event::default());
        }
        let (mut app, mut harness) = drawn(&page);
        type_into(&mut harness, "entry", "Call");
        open_page(
            &mut app,
            &mut harness,
            &[
                ToUi::Save(wire::SaveStatus::Saving),
                ToUi::Took { fired: 1 },
            ],
        );
        harness.click_named("form~tags").unwrap();
        drawn_window(&mut harness).flush();
        open_page(&mut app, &mut harness, &[ToUi::Took { fired: 2 }]);
        assert_eq!(
            shown_value(&harness, "Add a subtask").as_deref(),
            Some("Call")
        );
        let status = if refused {
            wire::SaveStatus::Failed("Out of space".into())
        } else {
            wire::SaveStatus::Saved
        };
        open_page(&mut app, &mut harness, &[ToUi::Save(status)]);
        assert_eq!(
            shown_value(&harness, "Add a subtask").unwrap_or_default(),
            if refused { "Call" } else { "" }
        );
        assert!(
            sent(&mut app)
                .iter()
                .any(|m| matches!(m, ToApp::Fire { event, .. } if event == "blur"))
        );
    }
}

/// A page that opens on another resource starts its entry empty: the letter typed into the
/// "Add a subtask" of the task before it is no part of the one now shown, though both pages draw
/// the entry under the same key.
#[test]
fn a_page_of_another_resource_starts_its_entry_empty() {
    let (mut app, mut harness) = drawn(&drafting_page(Level::Root, note("a")));
    type_into(&mut harness, "entry", "F");
    assert_eq!(
        shown_value(&harness, "Add a subtask").as_deref(),
        Some("F"),
        "the entry shows what was typed"
    );
    open_page(
        &mut app,
        &mut harness,
        &drafting_page(Level::Root, note("b")),
    );
    assert_eq!(
        shown_value(&harness, "Add a subtask").unwrap_or_default(),
        "",
        "the other task's entry starts empty"
    );
}

/// A page that opens on the resource it showed before, after it closed, keeps what was typed in
/// its entry: the person comes back to their unfinished words.
#[test]
fn a_page_opened_again_on_its_resource_keeps_its_entry() {
    let (mut app, mut harness) = drawn(&titled_page());
    open_page(
        &mut app,
        &mut harness,
        &drafting_page(Level::Detail, note("a")),
    );
    type_into(&mut harness, &format!("{DETAIL}entry"), "Find");
    open_page(&mut app, &mut harness, &[ToUi::Close]);
    open_page(
        &mut app,
        &mut harness,
        &drafting_page(Level::Detail, note("a")),
    );
    assert_eq!(
        shown_value(&harness, "Add a subtask").as_deref(),
        Some("Find"),
        "the same task's entry keeps the words typed"
    );
}

/// A field of an action's form over the window keeps what was typed when the page under it opens
/// on another resource: the form is no page's.
#[test]
fn a_forms_field_keeps_its_words_when_the_page_opens_elsewhere() {
    let (mut app, mut harness) = drawn(&drafting_page(Level::Root, note("a")));
    type_into(&mut harness, "form~tags", "urgent");
    open_page(
        &mut app,
        &mut harness,
        &drafting_page(Level::Root, note("b")),
    );
    assert_eq!(
        shown_value(&harness, "Tags").as_deref(),
        Some("urgent"),
        "the form's field keeps its words"
    );
}

/// A page with Add, which the app answers by putting the keyboard in a field, and the two fields
/// of a note: its title, empty, and its text after it.
fn a_note_and_add() -> Vec<ToUi> {
    let field = |key: &str, of: &str| {
        let mut input = UiNode::empty("ui.TextInput", key);
        input.binding = Some(crate::Binding {
            field: Some(("doc/notes:a".to_owned(), of.to_owned())),
            kind: Some("notes.Note".to_owned()),
            name: of.to_owned(),
        });
        input
    };
    let mut add = UiNode::empty("ui.Button", "add");
    add.props.insert("label".to_owned(), Value::text("Add"));
    add.events
        .insert("press".to_owned(), wire::Event::default());
    let mut page = UiNode::empty("stack", "page");
    page.children.push(add);
    page.children.push(field("title", "title"));
    page.children.push(field("text", "text"));
    let bound = |key: &str| ToUi::Bound {
        level: Level::Root,
        key: key.to_owned(),
        value: Value::text(""),
        acked: 0,
    };
    vec![
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree: page,
            front: None,
            capture_protected: false,
        },
        bound("title"),
        bound("text"),
    ]
}

/// What the person typed, as the app heard it: each field's key and the words it took, in the
/// order they went.
fn typed_words(heard: &[ToApp]) -> Vec<(String, String)> {
    heard
        .iter()
        .filter_map(|message| match message {
            ToApp::Splice { key, insert, .. }
            | ToApp::Edit {
                key, text: insert, ..
            } => Some((key.clone(), insert.clone())),
            _ => None,
        })
        .collect()
}

/// Letters and keys typed straight after a press the app has not answered wait together, and
/// reach what the press opened in the order they were typed: a letter, Tab and a letter put the
/// first letter in the field the press put the keyboard in and the second in the field after it.
#[test]
fn letters_and_keys_typed_after_a_press_reach_what_it_opened_in_their_order() {
    let (mut app, mut harness) = drawn(&a_note_and_add());
    harness.click_named("add").expect("Add stands");
    drawn_window(&mut harness).flush();
    assert_eq!(
        fired(&mut app).len(),
        1,
        "the press goes to the app at once"
    );
    harness.type_text("a");
    harness.key("Tab");
    harness.type_text("b");
    drawn_window(&mut harness).flush();
    assert_eq!(
        typed_words(&sent(&mut app)),
        [],
        "nothing typed goes before the press is answered"
    );
    send(
        &mut app,
        &[
            ToUi::Focus {
                key: Some("title".to_owned()),
            },
            ToUi::Took { fired: 1 },
        ],
    );
    drawn_window(&mut harness).receive();
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_eq!(
        typed_words(&sent(&mut app)),
        [
            ("title".to_owned(), "a".to_owned()),
            ("text".to_owned(), "b".to_owned())
        ],
        "the letter before Tab is the title's, the one after it the text's"
    );
}

/// An app that answers a press slowly is waited for: what the person typed after the press waits
/// for its answer long after the app would count as not responding, and reaches the title, in the
/// order it was typed, once the answer comes. No clock hands it on into a view they did not type
/// for.
#[test]
fn keys_typed_after_a_press_a_slow_app_answers_wait_for_its_answer() {
    let mut clock = tilo_process_services::time::testing::MonotonicHold::hold(
        tilo_process_services::time::now(),
    );
    let (mut app, mut harness) = drawn(&a_note_and_add());
    harness.click_named("title").expect("the title stands");
    drawn_window(&mut harness).flush();
    let _ = sent(&mut app);
    // A press the person did not make with the pointer (a shortcut, an agent's action) leaves the
    // keyboard in the title; the person types on there: a letter, Home, a letter.
    drawn_window(&mut harness).act(UiEvent::Press("add".to_owned()));
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    harness.type_text("a");
    harness.key("Home");
    harness.type_text("b");
    clock.advance(tilo_process_services::time::Duration::from_secs(60));
    for _ in 0..4 {
        let _ = harness.serve_due_deadlines();
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_eq!(
        typed_words(&sent(&mut app)),
        [],
        "an app that has not answered yet is still waited for, however long it takes"
    );
    answer_presses(&mut app, &mut harness);
    for _ in 0..3 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_eq!(
        drawn_window(&mut harness).bound_value("title"),
        Some(Value::text("ba")),
        "the keys reach the title once the answer came, in the order they were typed"
    );
}

/// What the person typed for what a press the app never answers opens, with no field to take it,
/// is let go once it waited longer than they can be thought to still mean it: never typed into the
/// page, and the window says it did not reach the app. (Letters typed into a field the person sees
/// stand in it, and go to the app with its answer.)
#[test]
fn keys_typed_after_a_press_an_app_never_answers_are_let_go_and_said_at_the_ceiling() {
    let mut clock = tilo_process_services::time::testing::MonotonicHold::hold(
        tilo_process_services::time::now(),
    );
    let (mut app, mut harness) = drawn(&a_note_and_add());
    harness.click_named("add").expect("Add stands");
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    harness.type_text("ab");
    let _ = harness.poll_frame();
    clock.advance(tilo_ui_base::interaction::HELD_INPUT_CEILING);
    let _ = harness.serve_due_deadlines();
    for _ in 0..3 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_eq!(typed_words(&sent(&mut app)), [], "nothing is typed");
    let said = ui::window_toolbar::notice().expect("the window says what it let go");
    assert!(
        said.text.contains("didn't reach"),
        "the notice says what the person typed did not reach the app: {}",
        said.text
    );
    // The app answers at last: nothing it let go reaches the page.
    answer_presses(&mut app, &mut harness);
    let _ = harness.poll_frame();
    drawn_window(&mut harness).flush();
    assert_eq!(
        typed_words(&sent(&mut app)),
        [],
        "what was let go stays gone"
    );
}

/// A key that waited for an answer and presses the app again when it goes on is a press like any
/// other: what was typed after it waits for that second answer, and reaches what the second press
/// opened, never the page the first one left.
#[test]
fn keys_after_a_waiting_key_that_presses_again_wait_for_its_answer() {
    let mut shown = a_note_and_add();
    let ToUi::Open { tree, .. } = &mut shown[0] else {
        panic!("the fixture opens its page first")
    };
    tree.children[0]
        .props
        .insert("keys".to_owned(), Value::List(vec![Value::text("F2")]));
    let (mut app, mut harness) = drawn(&shown);
    drawn_window(&mut harness).act(UiEvent::Press("add".to_owned()));
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the first press goes to the app");
    press(&mut harness, &[], "F2");
    harness.key("Tab");
    harness.type_text("b");
    drawn_window(&mut harness).flush();
    assert!(fired(&mut app).is_empty(), "F2 waits for the first answer");
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    drawn_window(&mut harness).receive();
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    let heard = sent(&mut app);
    assert_eq!(
        heard
            .iter()
            .filter(|message| matches!(message, ToApp::Fire { .. }))
            .count(),
        1,
        "once answered, F2 presses Add again: {heard:?}"
    );
    assert_eq!(
        typed_words(&heard),
        [],
        "Tab and the letter after F2 wait for its answer"
    );
    send(
        &mut app,
        &[
            ToUi::Focus {
                key: Some("title".to_owned()),
            },
            ToUi::Took { fired: 2 },
        ],
    );
    drawn_window(&mut harness).receive();
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_eq!(
        typed_words(&sent(&mut app)),
        [("text".to_owned(), "b".to_owned())],
        "Tab goes on from the title the second answer opened, and the letter after it is the text's"
    );
}

/// A click in the window after keys it holds for an answer waits behind them: Enter typed after
/// pressing Add, then a click on the text, never presses Add a second time on the page from before
/// the answer. Once the answer stands, Enter goes on from the title it opened and the click puts
/// the keyboard in the text, in the order the person made them.
#[test]
fn a_click_after_keys_held_for_an_answer_waits_behind_them() {
    let (mut app, mut harness) = drawn(&a_note_and_add());
    harness.click_named("add").expect("Add stands");
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    harness.key("Enter");
    harness.click_named("text").expect("the text stands");
    drawn_window(&mut harness).flush();
    assert!(
        fired(&mut app).is_empty(),
        "neither Enter nor the click acts before the answer"
    );
    send(
        &mut app,
        &[
            ToUi::Focus {
                key: Some("title".to_owned()),
            },
            ToUi::Took { fired: 1 },
        ],
    );
    drawn_window(&mut harness).receive();
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert!(
        fired(&mut app).is_empty(),
        "Enter went to the title the answer opened, and Add was pressed once"
    );
    harness.type_text("c");
    drawn_window(&mut harness).flush();
    assert_eq!(
        typed_words(&sent(&mut app)),
        [("text".to_owned(), "c".to_owned())],
        "the click, after Enter, left the keyboard in the text"
    );
}

/// A click in another window while one holds keys for its app's answer acts at once, and the
/// held keys stay with their window: they reach what its answer opened once it comes.
#[test]
fn a_click_in_another_window_acts_at_once_and_the_held_keys_stay() {
    let (mut held_app, mut held) = drawn(&a_note_and_add());
    let (mut other_app, mut other) = drawn(&a_note_and_add());
    held.click_named("add").expect("Add stands");
    drawn_window(&mut held).flush();
    assert_eq!(fired(&mut held_app).len(), 1, "the press goes to its app");
    held.type_text("a");
    held.key("Tab");
    held.type_text("b");
    other.click_named("add").expect("the other Add stands");
    drawn_window(&mut other).flush();
    assert_eq!(
        fired(&mut other_app).len(),
        1,
        "the click in the other window presses at once"
    );
    drawn_window(&mut held).flush();
    assert_eq!(
        typed_words(&sent(&mut held_app)),
        [],
        "the first window still holds what was typed in it"
    );
    send(
        &mut held_app,
        &[
            ToUi::Focus {
                key: Some("title".to_owned()),
            },
            ToUi::Took { fired: 1 },
        ],
    );
    drawn_window(&mut held).receive();
    for _ in 0..4 {
        let _ = held.poll_frame();
    }
    drawn_window(&mut held).flush();
    assert_eq!(
        typed_words(&sent(&mut held_app)),
        [
            ("title".to_owned(), "a".to_owned()),
            ("text".to_owned(), "b".to_owned())
        ],
        "the held keys reach what the answer opened, in order"
    );
}

/// Letters typed in a window before its app sent its first view wait for that view, and reach
/// the field it puts the keyboard in.
#[test]
fn letters_typed_before_the_first_view_reach_its_field() {
    let (mut app, window) = window();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.relayout();
    harness.type_text("hi");
    for _ in 0..3 {
        let _ = harness.poll_frame();
    }
    let mut page = a_note_and_add();
    page.push(ToUi::Focus {
        key: Some("title".to_owned()),
    });
    send(&mut app, &page);
    drawn_window(&mut harness).receive();
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_eq!(
        drawn_window(&mut harness).bound_value("title"),
        Some(Value::text("hi")),
        "the letters typed before the view reached the title it put the keyboard in"
    );
}

/// Letters typed ahead of the first view are kept for its field only while a person could still
/// mean them: a view that arrives and moves the keyboard elsewhere takes none of them, and a
/// focus request long after they were typed never does.
#[test]
fn letters_kept_for_the_first_view_do_not_land_in_a_later_focus() {
    let mut clock = tilo_process_services::time::testing::MonotonicHold::hold(
        tilo_process_services::time::now(),
    );
    let (mut app, window) = window();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.relayout();
    harness.type_text("hi");
    for _ in 0..3 {
        let _ = harness.poll_frame();
    }
    // The first view stands with no field taking the keyboard: the letters keep their place for
    // the field it would open, and none opened.
    send(&mut app, &a_note_and_add());
    drawn_window(&mut harness).receive();
    harness.relayout();
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).bound_value("title"),
        Some(Value::text("")),
        "a first view that places the keyboard nowhere takes no letters"
    );
    // Long after, the app moves the keyboard: that move answers no press, and the letters were
    // typed for what no longer is.
    clock.advance(tilo_process_services::time::Duration::from_secs(20 * 60));
    let _ = harness.serve_due_deadlines();
    for _ in 0..3 {
        let _ = harness.poll_frame();
    }
    let said = ui::window_toolbar::notice().expect("the window says what it let go");
    assert!(
        said.text.contains("Nothing took what you typed"),
        "the notice says the field took none of the letters: {}",
        said.text
    );
    send(
        &mut app,
        &[ToUi::Focus {
            key: Some("title".to_owned()),
        }],
    );
    drawn_window(&mut harness).receive();
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_eq!(
        drawn_window(&mut harness).bound_value("title"),
        Some(Value::text("")),
        "letters let go do not land in a keyboard the app moves much later"
    );
}

/// A control `name` of a page that edits `key`, so two fields can stand in one view.
fn named_field(key: &str, name: &str) -> UiNode {
    let mut control = UiNode::empty("ui.TextInput", key);
    control.binding = Some(crate::Binding {
        field: Some(("doc/notes:a".to_owned(), key.to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: name.to_owned(),
    });
    control
        .props
        .insert("bind".to_owned(), Value::text("value"));
    control
}

fn named_page(nodes: Vec<UiNode>) -> Vec<ToUi> {
    let mut page = UiNode::empty("stack", "page");
    page.children = nodes;
    let mut page = vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: page,
        front: None,
        capture_protected: false,
    }];
    for key in ["first", "second"] {
        page.push(ToUi::Bound {
            level: Level::Root,
            key: key.to_owned(),
            value: Value::text(""),
            acked: 0,
        });
    }
    page
}

/// What the field called `name` shows now.
fn field_text(harness: &ui::headless::Driver, name: &str) -> String {
    shown_value(harness, name).unwrap_or_default()
}

/// The window asks the keyboard for `key` as a press or a view named it, and the frame that would
/// place it has not run yet.
fn ask_for(harness: &mut ui::headless::Driver, key: &str) {
    drawn_window(harness).focus_request = Some(key.to_owned());
}

/// Type `text` with no frame between the keys, as a person typing faster than the display draws.
fn type_without_a_frame(harness: &mut ui::headless::Driver, text: &str) {
    harness.set_coalesce_input_frames(true);
    harness.type_text(text);
    harness.set_coalesce_input_frames(false);
}

#[test]
fn a_page_update_does_not_move_typing_back_to_the_title() {
    let mut page = named_page(vec![
        named_field("first", "Title"),
        named_field("second", "Body"),
    ]);
    if let ToUi::Open { tree, .. } = &mut page[0] {
        *tree = shell_node("notes", &[], vec![("content", vec![tree.clone()])]);
    }
    let (mut app, mut harness) = drawn(&page);
    // The host picked up the new page's default focus request. The person
    // chose its body before the app returned the first edit.
    let window = drawn_window(&mut harness);
    window.focus_opened();
    assert_eq!(window.take_focus_request().as_deref(), Some("first"));
    harness.click_named("second").expect("the body is drawn");
    harness.type_text("Wr");
    drawn_window(&mut harness).flush();
    send(
        &mut app,
        &[ToUi::Bound {
            level: Level::Root,
            key: "second".to_owned(),
            value: Value::text("Wr"),
            acked: 2,
        }],
    );
    drawn_window(&mut harness).receive();
    assert_eq!(drawn_window(&mut harness).take_focus_request(), None);
    harness.type_text("itten");
    assert_eq!(field_text(&harness, "Body"), "Written");
    assert_eq!(field_text(&harness, "Title"), "");
}

/// The keys typed before a field takes the keyboard reach that field, not the one the keyboard
/// was in: the person pointed at a field and typed before the window placed it.
#[test]
fn keys_typed_before_the_second_field_takes_the_keyboard_reach_it() {
    let (_app, mut harness) = drawn(&named_page(vec![
        named_field("first", "First"),
        named_field("second", "Second"),
    ]));
    harness
        .click_named("first")
        .expect("the first field is drawn");
    drawn_window(&mut harness).flush();
    harness.relayout();
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("first")
    );
    ask_for(&mut harness, "second");
    type_without_a_frame(&mut harness, "AB");
    harness.relayout();
    assert_eq!(
        field_text(&harness, "Second"),
        "AB",
        "the keys typed before the field took the keyboard are its own"
    );
    assert_eq!(
        field_text(&harness, "First"),
        "",
        "the field left holds nothing"
    );
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("second"),
        "the keyboard went where the person typed"
    );
}

/// A burst typed while the field it was meant for is not built yet waits for it, and reaches it,
/// in the order it was typed, once the view that draws it stands.
#[test]
fn a_burst_typed_before_the_field_appears_reaches_it_in_order() {
    let (mut app, mut harness) = drawn(&named_page(vec![named_field("first", "First")]));
    harness
        .click_named("first")
        .expect("the first field is drawn");
    drawn_window(&mut harness).flush();
    harness.relayout();
    ask_for(&mut harness, "second");
    type_without_a_frame(&mut harness, "abc");
    send(
        &mut app,
        &named_page(vec![
            named_field("first", "First"),
            named_field("second", "Second"),
        ]),
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    harness.relayout();
    assert_eq!(
        field_text(&harness, "Second"),
        "abc",
        "the burst reached the field that appeared, in the order typed"
    );
    assert_eq!(
        field_text(&harness, "First"),
        "",
        "nothing went to the old field"
    );
}

/// Enter and Escape typed behind the wait go to the field when it takes the keyboard, in the
/// order they were pressed, and the words typed before them are not overtaken.
#[test]
fn enter_and_escape_wait_with_the_words_and_keep_their_order() {
    let (_app, mut harness) = drawn(&named_page(vec![
        named_field("first", "First"),
        named_field("second", "Second"),
    ]));
    harness
        .click_named("first")
        .expect("the first field is drawn");
    drawn_window(&mut harness).flush();
    harness.relayout();
    ask_for(&mut harness, "second");
    harness.set_coalesce_input_frames(true);
    harness.type_text("a");
    harness.key("Enter");
    harness.key("Escape");
    harness.set_coalesce_input_frames(false);
    harness.relayout();
    assert_eq!(
        field_text(&harness, "Second"),
        "a",
        "the word reached the field before the named keys did"
    );
    assert_eq!(
        field_text(&harness, "First"),
        "",
        "no key was left in the field the keyboard was leaving"
    );
}

/// A chord declared by a control waits behind the field's keyboard with its modifier, and runs
/// once the field has it, after the words typed before it.
#[test]
fn a_declared_shortcut_waits_and_runs_with_its_modifier_after_the_words() {
    let mut save = UiNode::empty("ui.Button", "save");
    save.props.insert("label".to_owned(), Value::text("Save"));
    save.props.insert("key".to_owned(), Value::text("Ctrl+s"));
    save.events
        .insert("press".to_owned(), wire::Event::default());
    let (mut app, mut harness) = drawn(&named_page(vec![
        named_field("first", "First"),
        named_field("second", "Second"),
        save,
    ]));
    harness
        .click_named("first")
        .expect("the first field is drawn");
    drawn_window(&mut harness).flush();
    harness.relayout();
    sent(&mut app);
    ask_for(&mut harness, "second");
    harness.set_coalesce_input_frames(true);
    harness.type_text("a");
    harness.set_modifiers(&["ctrl".to_owned()]);
    harness.key("s");
    harness.set_modifiers(&[]);
    harness.set_coalesce_input_frames(false);
    harness.relayout();
    drawn_window(&mut harness).flush();
    let messages = sent(&mut app);
    let word = messages.iter().position(|message| {
        matches!(
            message,
            ToApp::Edit { key, text, .. } | ToApp::Splice { key, insert: text, .. }
                if key == "second" && text == "a"
        )
    });
    let fired = messages
        .iter()
        .position(|message| matches!(message, ToApp::Fire { key, .. } if key == "save"));
    assert!(
        word.is_some() && fired.is_some() && word < fired,
        "the word typed before the chord goes first, and the chord runs after it: {messages:?}"
    );
}

/// An input method's composition and commit typed before the field takes the keyboard are held
/// with the rest, and the committed words land in that field.
#[test]
fn an_ime_composition_waits_and_commits_in_the_field() {
    let (_app, mut harness) = drawn(&named_page(vec![
        named_field("first", "First"),
        named_field("second", "Second"),
    ]));
    harness
        .click_named("first")
        .expect("the first field is drawn");
    drawn_window(&mut harness).flush();
    harness.relayout();
    harness.set_coalesce_input_frames(true);
    ask_for(&mut harness, "second");
    harness.send(&ui::winit::event::WindowEvent::Ime(
        ui::winit::event::Ime::Preedit("に".to_owned(), None),
    ));
    harness.commit_text("に");
    harness.set_coalesce_input_frames(false);
    harness.relayout();
    assert!(
        field_text(&harness, "Second").contains('に'),
        "the committed composition is the field's: {:?}",
        field_text(&harness, "Second")
    );
    assert_eq!(
        field_text(&harness, "First"),
        "",
        "nothing went to the old field"
    );
}

/// A press of the pointer during the wait lets the keys go first, into the field they were typed
/// for, and then puts the keyboard where the person pointed.
#[test]
fn a_press_during_the_wait_lets_the_keys_go_first() {
    let (_app, mut harness) = drawn(&named_page(vec![
        named_field("first", "First"),
        named_field("second", "Second"),
    ]));
    harness
        .click_named("first")
        .expect("the first field is drawn");
    drawn_window(&mut harness).flush();
    harness.relayout();
    ask_for(&mut harness, "second");
    type_without_a_frame(&mut harness, "AB");
    harness
        .click_named("first")
        .expect("the first field is drawn");
    assert_eq!(
        field_text(&harness, "Second"),
        "AB",
        "the keys typed before the press reached the field they were typed for"
    );
    assert_eq!(
        field_text(&harness, "First"),
        "",
        "they did not land in the field the press chose"
    );
    assert_eq!(
        drawn_window(&mut harness).focused_field().as_deref(),
        Some("first"),
        "the press moved the keyboard where the person pointed"
    );
}

/// A field's hint is what a person reads where the text goes: its accessibility placeholder, as
/// a document's hint is, apart from its value and its instructions.
#[test]
fn a_fields_hint_is_its_placeholder() {
    let (_app, harness) = drawn(&bound_page(
        "ui.TextInput",
        &[("placeholder", Value::text("Write a title"))],
        Value::text(""),
    ));
    let named = node_named(&harness, "Field");
    let described = harness
        .a11y_nodes()
        .into_iter()
        .find(|(id, _)| *id == named)
        .map(|(_, node)| node)
        .expect("the field is in the tree");
    assert_eq!(
        described.placeholder(),
        Some("Write a title"),
        "the hint is said as the placeholder it is"
    );
}

/// A click after the search chord, both made while the app has not answered a press, waits
/// behind the chord: once the answer stands, the search opens first and takes the click, so Add
/// under it is not pressed a second time.
#[test]
fn a_click_after_the_search_chord_behind_a_press_waits_behind_the_chord() {
    let (mut app, mut harness) = drawn(&a_note_and_add());
    harness.click_named("add").expect("Add stands");
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    press(&mut harness, &["command"], "k");
    harness.click_named("add").expect("Add stands");
    drawn_window(&mut harness).flush();
    assert!(
        fired(&mut app).is_empty() && !harness.palette_shown(),
        "neither the chord nor the click acts before the answer"
    );
    answer_presses(&mut app, &mut harness);
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert!(
        fired(&mut app).is_empty(),
        "the search the chord opened took the click: Add was pressed once"
    );
}

/// Whether the window's search shows `query` in its field, as a person reads it there.
fn searching_for(harness: &ui::headless::Driver, query: &str) -> bool {
    harness.palette_shown()
        && harness.a11y_nodes().into_iter().any(|(_, node)| {
            matches!(
                node.role(),
                ui::accesskit::Role::TextInput | ui::accesskit::Role::SearchInput
            ) && node.value() == Some(query)
        })
}

/// The search chord typed straight after a press the app has not answered waits with the letters
/// typed after it, and once the answer stands it opens search, and the letters are its query,
/// never words for the note the press left the keyboard near.
#[test]
fn a_search_chord_typed_after_a_press_opens_search_with_the_letters_after_it() {
    let (mut app, mut harness) = drawn(&a_note_and_add());
    harness.click_named("add").expect("Add stands");
    drawn_window(&mut harness).flush();
    assert_eq!(
        fired(&mut app).len(),
        1,
        "the press goes to the app at once"
    );
    press(&mut harness, &["command"], "k");
    harness.type_text("ab");
    assert!(
        !harness.palette_shown(),
        "the chord waits for the press before it"
    );
    answer_presses(&mut app, &mut harness);
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert!(
        searching_for(&harness, "ab"),
        "the search opened, and the letters typed after its chord are its query"
    );
    assert_eq!(
        typed_words(&sent(&mut app)),
        [],
        "nothing typed after the chord went to the app"
    );
}

/// A slow app keeps the window's search behind its press until it answers: the chord opens search
/// then, and the letters after it are its query, however long the answer took.
#[test]
fn a_search_chord_behind_a_press_a_slow_app_answers_opens_after_its_answer() {
    let mut clock = tilo_process_services::time::testing::MonotonicHold::hold(
        tilo_process_services::time::now(),
    );
    let (mut app, mut harness) = drawn(&a_note_and_add());
    harness.click_named("add").expect("Add stands");
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    press(&mut harness, &["command"], "k");
    harness.type_text("ab");
    clock.advance(tilo_process_services::time::Duration::from_secs(60));
    for _ in 0..4 {
        let _ = harness.serve_due_deadlines();
        let _ = harness.poll_frame();
    }
    assert!(
        !harness.palette_shown(),
        "an app that has not answered yet is still waited for"
    );
    answer_presses(&mut app, &mut harness);
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    assert!(
        searching_for(&harness, "ab"),
        "the search opened once the app answered, with the letters after it"
    );
}

/// A letter, Tab and a letter typed after a press, with no field holding the keyboard and an
/// answer that puts it in none, keep their order: the letter before Tab waits for a field, Tab
/// puts the keyboard in the first one, and both letters reach it as they were typed.
#[test]
fn a_letter_tab_and_a_letter_with_no_field_focused_keep_their_order() {
    let mut shown = a_note_and_add();
    let ToUi::Open { tree, .. } = &mut shown[0] else {
        panic!("the fixture opens its page first")
    };
    // The note's fields come first, so Tab from nowhere reaches its title.
    tree.children.rotate_left(1);
    let (mut app, mut harness) = drawn(&shown);
    drawn_window(&mut harness).act(UiEvent::Press("add".to_owned()));
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    harness.type_text("a");
    harness.key("Tab");
    harness.type_text("b");
    drawn_window(&mut harness).flush();
    assert_eq!(
        typed_words(&sent(&mut app)),
        [],
        "nothing goes before the answer"
    );
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    drawn_window(&mut harness).receive();
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_eq!(
        drawn_window(&mut harness).bound_value("title"),
        Some(Value::text("ab")),
        "the letter typed before Tab goes first: {:?}",
        typed_words(&sent(&mut app))
    );
}

/// Letters kept for the field the app's answer puts the keyboard in stay out of a field the person
/// moved the keyboard to, whatever the app sends next.
#[test]
fn kept_letters_stay_out_of_a_field_the_person_chose_when_the_app_sends_more() {
    let (mut app, mut harness) = drawn(&a_note_and_add());
    drawn_window(&mut harness).act(UiEvent::Press("add".to_owned()));
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    harness.type_text("a");
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    drawn_window(&mut harness).receive();
    for _ in 0..2 {
        let _ = harness.poll_frame();
    }
    for _ in 0..3 {
        harness.key("Tab");
        let _ = harness.poll_frame();
        if drawn_window(&mut harness)
            .focused_field()
            .is_some_and(|field| field.ends_with("title"))
        {
            break;
        }
    }
    assert!(
        drawn_window(&mut harness)
            .focused_field()
            .is_some_and(|field| field.ends_with("title")),
        "Tab reaches the title"
    );
    // The app sends more, the keyboard in the title the person put it in.
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    drawn_window(&mut harness).receive();
    for _ in 0..2 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    let words = typed_words(&sent(&mut app));
    assert!(
        !drawn_window(&mut harness)
            .bound_value("title")
            .is_some_and(|title| title == Value::text("a")),
        "the kept letter stays out of the title: {words:?}"
    );
    assert!(
        words.is_empty(),
        "nothing is typed for the person: {words:?}"
    );
}

/// A letter typed before Tab, both typed while a press the app has not answered waits, is typed
/// into the field Tab reaches as Tab lands: it never waits for the key after Tab.
#[test]
fn a_letter_typed_before_tab_goes_into_the_field_tab_reaches() {
    let mut shown = a_note_and_add();
    let ToUi::Open { tree, .. } = &mut shown[0] else {
        panic!("the fixture opens its page first")
    };
    // The note's fields come first, so Tab from nowhere reaches its title.
    tree.children.rotate_left(1);
    let (mut app, mut harness) = drawn(&shown);
    drawn_window(&mut harness).act(UiEvent::Press("add".to_owned()));
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    harness.type_text("a");
    harness.key("Tab");
    drawn_window(&mut harness).flush();
    assert_eq!(
        typed_words(&sent(&mut app)),
        [],
        "nothing goes before the answer"
    );
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    drawn_window(&mut harness).receive();
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_eq!(
        drawn_window(&mut harness).bound_value("title"),
        Some(Value::text("a")),
        "the letter before Tab goes into the title as Tab reaches it: {:?}",
        typed_words(&sent(&mut app))
    );
}

/// A letter typed once the app's answer is there was typed at what the person saw: nothing keeps
/// it for a field a later press opens.
#[test]
fn a_letter_typed_after_the_answer_is_kept_for_no_field() {
    let (mut app, mut harness) = drawn(&a_note_and_add());
    drawn_window(&mut harness).act(UiEvent::Press("add".to_owned()));
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    drawn_window(&mut harness).receive();
    for _ in 0..2 {
        let _ = harness.poll_frame();
    }
    harness.type_text("a");
    drawn_window(&mut harness).act(UiEvent::Press("add".to_owned()));
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "Add is pressed again");
    send(
        &mut app,
        &[
            ToUi::Took { fired: 2 },
            ToUi::Focus {
                key: Some("title".to_owned()),
            },
        ],
    );
    drawn_window(&mut harness).receive();
    for _ in 0..4 {
        let _ = harness.poll_frame();
    }
    drawn_window(&mut harness).flush();
    assert_ne!(
        drawn_window(&mut harness).bound_value("title"),
        Some(Value::text("a")),
        "a letter typed after the answer is not the title's: {:?}",
        typed_words(&sent(&mut app))
    );
}

/// A key a view declares is its own press, whatever was typed before it: after the app answered a
/// press and put the keyboard nowhere, a one-letter shortcut presses its control again rather than
/// being kept for a field.
#[test]
fn a_declared_letter_after_an_answered_press_presses_its_control() {
    let mut shown = a_note_and_add();
    let ToUi::Open { tree, .. } = &mut shown[0] else {
        panic!("the fixture opens its page first")
    };
    tree.children[0]
        .props
        .insert("keys".to_owned(), Value::List(vec![Value::text("n")]));
    let (mut app, mut harness) = drawn(&shown);
    drawn_window(&mut harness).act(UiEvent::Press("add".to_owned()));
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "the press goes to the app");
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    drawn_window(&mut harness).receive();
    for _ in 0..2 {
        let _ = harness.poll_frame();
    }
    harness.type_text("n");
    drawn_window(&mut harness).flush();
    assert_eq!(fired(&mut app).len(), 1, "n presses Add again");
}

/// Send the request over the same channel as the language host. The test
/// engine answers on the next poll, including a possible follow-up log read.
fn page_answer(
    app: &mut local::End,
    window: &mut AppWindow,
    id: u32,
    by: Option<wire::PageInvoker>,
    request: &serde_json::Value,
) -> serde_json::Value {
    let request = serde_json::to_vec(request).unwrap();
    let call = match by {
        Some(invoker) => ToUi::PageFor {
            request_id: id,
            invoker,
            request,
        },
        None => ToUi::Page {
            request_id: id,
            request,
        },
    };
    send(app, &[call]);
    window.receive();
    for _ in 0..2 {
        window.send_turn();
        for message in sent(app) {
            if let ToApp::PageAnswer { request_id, answer } = message {
                assert_eq!(request_id, id);
                return serde_json::from_slice(&answer).unwrap();
            }
        }
    }
    panic!("no answer for request {id}")
}

fn page_owner() -> wire::PageInvoker {
    wire::PageInvoker {
        actor: tilo_actions::ActionInvoker::person("ada").acting.by,
        access: wire::PageAccess::Operate,
        local_owner: true,
        device: None,
    }
}

fn page_agent(name: &str, device: Option<(&str, &str)>) -> wire::PageInvoker {
    wire::PageInvoker {
        actor: tilo_actions::ActionInvoker::agent(name, "ada").acting.by,
        access: wire::PageAccess::Operate,
        local_owner: false,
        device: device.map(|(id, name)| (id.to_owned(), name.to_owned())),
    }
}

#[cfg(unix)]
mod recovering_pages {
    use super::*;
    use std::sync::Arc;
    use tilo_page_engine::PageSession;
    use tilo_render_protocol::channel::Channel;
    use tilo_webview::{WebViewCommand, WebViewEvent, test_engine::TestEngine};

    const APP: &str = "so.tilo.browser";
    const ITEM: &str = "root-pages/one";
    const URL: &str = "https://page.test/one";

    fn page(item: &str, url: &str) -> Vec<ToUi> {
        let mut tree = UiNode::empty("stack", "content");
        let mut address = UiNode::empty("ui.TextInput", "address");
        address.binding = Some(crate::Binding {
            field: None,
            kind: None,
            name: "Address".into(),
        });
        address.props.insert("verbatim".into(), Value::Bool(true));
        address.props.insert("bind".into(), Value::text("value"));
        for name in ["cancel", "changed", "submit"] {
            address.events.insert(name.into(), wire::Event::default());
        }
        let mut web = UiNode::empty("ui.WebView", "page");
        web.props.insert("uri".into(), Value::text(url));
        web.props.insert("continuable".into(), Value::Bool(true));
        web.props.insert("fill".into(), Value::Float(1.0));
        tree.children = vec![address, web];
        vec![
            ToUi::PageItem {
                item: item.into(),
                beside: false,
            },
            ToUi::Open {
                level: Level::Root,
                target: ResourceRef {
                    id: "root-pages".into(),
                    ty: "Browser".into(),
                },
                tree,
                front: None,
                capture_protected: false,
            },
            ToUi::Bound {
                level: Level::Root,
                key: "address".into(),
                value: Value::text(url),
                acked: 0,
            },
        ]
    }

    fn opening(invoker: wire::PageInvoker, operation: &str) -> ToUi {
        ToUi::PageFor {
            request_id: 1,
            invoker,
            request: serde_json::json!({ "op": operation })
                .to_string()
                .into_bytes(),
        }
    }

    fn resume(item: &str, invoker: wire::PageInvoker) -> ToUi {
        ToUi::ResumePage {
            item: item.into(),
            invoker,
        }
    }

    fn connected() -> (wire::unix::ChannelTransport, AppWindow, Arc<TestEngine>) {
        let (app, view) = Channel::pair().unwrap();
        let mut app = wire::unix::ChannelTransport::new(app).unwrap();
        let view = wire::unix::ChannelTransport::new(view).unwrap();
        let mut shown = AppWindow::new(Box::new(view), Vec::new());
        shown.set_app_id(APP);
        let engine = TestEngine::new();
        shown
            .page
            .borrow_mut()
            .replace(PageSession::new(engine.clone()));
        let mut messages = vec![opening(page_owner(), "sign_ins")];
        messages.extend(page(ITEM, URL));
        app.send(wire::encode_batch(&messages).unwrap()).unwrap();
        assert!(shown.receive());
        assert!(shown.failed().is_none(), "{:?}", shown.failed());
        shown.flush();
        while app.recv().unwrap().is_some() {}
        assert_eq!(engine.current_uri().as_deref(), Some(URL));
        (app, shown, engine)
    }

    /// The original app connection really hangs up. The actual engine stays
    /// in the window, even while an error covers its view.
    fn disconnected() -> (AppWindow, Arc<TestEngine>) {
        let (app, mut shown, engine) = connected();
        shown.act(UiEvent::Edit("address".into(), "unsubmitted".into()));
        shown.tell(ToApp::Undo);
        drop(app);
        shown.flush();
        shown.receive();
        assert!(shown.failed().is_some());
        assert_eq!(
            shown.bound_value("address"),
            Some(Value::text("unsubmitted"))
        );
        (shown, engine)
    }

    fn replacement(shown: &AppWindow) -> (local::End, AppWindow) {
        let (app, mut next) = window();
        next.set_app_id(APP);
        assert!(next.begin_page_recovery(shown, ITEM.into()));
        (app, next)
    }

    fn article_pixels(window: &ui::headless::Driver) -> usize {
        let colour = TestEngine::page_color(URL);
        window
            .render_rgba()
            .chunks_exact(4)
            .filter(|pixel| {
                pixel
                    .iter()
                    .zip(colour)
                    .all(|(&actual, expected)| actual.abs_diff(expected) <= 2)
            })
            .count()
    }

    #[test]
    fn page_recovery_keeps_the_drawn_article_local_and_inert_during_an_outage() {
        use tilo_ui_webview::paint;
        let (first, mut shown, engine) = connected();
        let closed = Rc::new(std::cell::Cell::new(false));
        let peer = Rc::clone(&closed);
        shown.watch_page_peer(move || peer.get());
        let mut window = ui::headless::Driver::new(ui::State::new(), Box::new(shown), (640, 480));
        window.relayout();
        window.relayout();
        assert!(
            article_pixels(&window) > 16_000,
            "the article was on screen"
        );
        let shown = drawn_window(&mut window);
        shown.act(UiEvent::Edit("address".into(), "next address".into()));
        shown.flush();
        paint::set_share_watched(true);
        paint::queue_share(paint::SharedFrame::whole(vec![1], [0.0; 4], 1.0));
        drop(first);
        closed.set(true);
        assert!(shown.receive());
        assert!(shown.paused_page());
        assert!(!paint::share_watched());
        assert!(paint::take_share_frames().is_empty());
        window.relayout();
        assert!(
            article_pixels(&window) > 16_000,
            "the article survived the disconnect"
        );
        let before = engine.commands().len();
        window.click_at(320.0, 220.0);
        window.key("Enter");
        drawn_window(&mut window).page_recovery_refused();
        window.relayout();
        assert!(
            article_pixels(&window) > 16_000,
            "a refused replacement kept the same article"
        );
        assert_eq!(engine.commands().len(), before, "no input reached the site");
        let shown = drawn_window(&mut window);
        assert_eq!(
            shown.bound_value("address"),
            Some(Value::text("next address"))
        );
        let (mut app, mut next) = replacement(shown);
        send(&mut app, &[resume(ITEM, page_owner())]);
        send(&mut app, &page(ITEM, URL));
        next.receive();
        assert_eq!(next.resume_page(shown), PageRecovery::Resumed);
        assert_eq!(
            next.bound_value("address"),
            Some(Value::text("next address"))
        );
        let kept: tilo_webview::SharedEngine = engine;
        assert!(Arc::ptr_eq(
            &crate::page_runner::engine_of(&next.page),
            &kept
        ));
    }

    #[test]
    fn page_recovery_keeps_the_article_visible_and_inert_until_the_taller_frame_arrives() {
        let (first, mut shown, engine) = connected();
        let closed = Rc::new(std::cell::Cell::new(false));
        let peer = Rc::clone(&closed);
        shown.watch_page_peer(move || peer.get());
        let mut window = ui::headless::Driver::new(ui::State::new(), Box::new(shown), (640, 480));
        window.relayout();
        let old = laid_rect(&window, "WebView").expect("the original page");
        let original = article_pixels(&window);
        assert!(original > 16_000);
        let shown = drawn_window(&mut window);
        drop(first);
        closed.set(true);
        assert!(shown.receive());
        assert!(shown.paused_page());

        // The address suggestions have closed. The engine still holds the frame
        // it painted while those rows took up part of the article's height.
        engine.hold_frames(true);
        let (mut app, mut next) = replacement(shown);
        send(&mut app, &[resume(ITEM, page_owner())]);
        send(&mut app, &page(ITEM, URL));
        next.receive();
        assert_eq!(next.resume_page(shown), PageRecovery::Resumed);
        let mut restored = ui::headless::Driver::new(ui::State::new(), Box::new(next), (640, 584));
        let taller = laid_rect(&restored, "WebView").expect("the resumed page");
        assert!(taller.height() > old.height());
        assert_eq!(
            article_pixels(&restored),
            original,
            "the first draw keeps the article at its original scale"
        );

        let input = || {
            engine
                .commands()
                .into_iter()
                .filter_map(|command| match command {
                    WebViewCommand::MouseButton { down, .. } => {
                        Some(if down { "down" } else { "up" })
                    }
                    WebViewCommand::Key { .. }
                    | WebViewCommand::ImeCommit(_)
                    | WebViewCommand::ImeComposition { .. } => Some("text"),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let point = taller.center();
        restored.click_at(point.x, point.y);
        restored.key("x");
        restored.press_and_hold_at(point.x, point.y);
        assert!(input().is_empty(), "the old picture received site input");

        engine.hold_frames(false);
        restored.relayout();
        assert!(
            article_pixels(&restored) > original,
            "the page filled the extra space"
        );
        restored.release_here();
        assert!(input().is_empty(), "the repaint replayed input");
        restored.click_at(point.x, point.y);
        assert_eq!(input(), ["down", "up"]);
        restored.key("x");
        assert!(input().contains(&"text"), "typing reached the live page");
    }

    #[test]
    fn page_recovery_never_keeps_an_ordinary_picture_after_a_profile_switch() {
        let (host, mut shown, _) = connected();
        let closed = Rc::new(std::cell::Cell::new(false));
        let peer = Rc::clone(&closed);
        shown.watch_page_peer(move || peer.get());
        let mut window = ui::headless::Driver::new(ui::State::new(), Box::new(shown), (640, 480));
        window.relayout();
        window.relayout();
        let shown = drawn_window(&mut window);
        shown
            .page
            .borrow_mut()
            .replace(PageSession::unavailable_private("private".into()));
        drop(host);
        closed.set(true);
        assert!(shown.receive());
        assert!(shown.capture_protected());
        assert!(
            !shown.paused_page(),
            "the previous picture is no longer eligible"
        );
    }

    #[test]
    fn page_recovery_retains_the_live_engine_and_local_draft_after_hangup() {
        let (mut shown, engine) = disconnected();
        let (mut app, mut next) = replacement(&shown);
        send(&mut app, &[resume(ITEM, page_owner())]);
        next.receive();
        next.flush();
        assert!(sent(&mut app).is_empty());
        assert!(next.page.borrow().is_none());
        assert_eq!(next.resume_page(&mut shown), PageRecovery::Waiting);
        next.act(UiEvent::Edit("address".into(), "not live yet".into()));
        next.tell(ToApp::Undo);
        send(&mut app, &page(ITEM, URL));
        next.receive();
        next.flush();
        assert_eq!(next.resume_page(&mut shown), PageRecovery::Resumed);
        assert!(matches!(sent(&mut app).as_slice(), [ToApp::PageResumed { item }] if item == ITEM));
        assert!(shown.page.borrow().is_none());
        let kept: tilo_webview::SharedEngine = engine.clone();
        assert!(Arc::ptr_eq(
            &crate::page_runner::engine_of(&next.page),
            &kept
        ));
        assert_eq!(
            next.bound_value("address"),
            Some(Value::text("unsubmitted"))
        );
        next.flush();
        assert!(
            !sent(&mut app)
                .into_iter()
                .any(|message| press_of(&message).is_some())
        );
        let loads = engine
            .commands()
            .into_iter()
            .filter(|command| {
                matches!(
                    command,
                    WebViewCommand::Navigate(_)
                        | WebViewCommand::ScopedNavigation { .. }
                        | WebViewCommand::Reload
                )
            })
            .count();
        assert_eq!(loads, 1, "only the initial page loaded");
        let answer = page_answer(
            &mut app,
            &mut next,
            5,
            Some(page_owner()),
            &serde_json::json!({"op":"navigate", "url":"https://page.test/two"}),
        );
        assert_eq!(answer["ok"], true);
        assert_eq!(
            engine.current_uri().as_deref(),
            Some("https://page.test/two")
        );
    }

    #[test]
    fn page_recovery_escape_restores_the_address_without_a_host_echo() {
        let (mut shown, _) = disconnected();
        let (mut app, mut next) = replacement(&shown);
        send(&mut app, &[resume(ITEM, page_owner())]);
        send(&mut app, &page(ITEM, URL));
        next.receive();
        assert_eq!(next.resume_page(&mut shown), PageRecovery::Resumed);
        let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(next), (1280, 800));
        harness.relayout();
        harness.click_named("address").unwrap();
        harness.relayout();
        assert_eq!(field_text(&harness, "Address"), "unsubmitted");
        let _ = sent(&mut app);
        press(&mut harness, &[], "Escape");
        harness.relayout();
        assert_eq!(field_text(&harness, "Address"), URL);
        let actions: Vec<_> = sent(&mut app)
            .into_iter()
            .filter(|message| press_of(message).is_some())
            .collect();
        assert!(
            matches!(actions.as_slice(), [ToApp::Fire { event, .. }] if event == "cancel"),
            "{actions:?}"
        );
    }

    #[test]
    fn page_recovery_keeps_an_address_draft_only_for_the_same_committed_url() {
        // Exercise the handover of two already received trees, independent
        // of how the input formats the address while the field is at rest.
        fn field(window: &mut AppWindow) -> &mut UiNode {
            window
                .root
                .as_mut()
                .unwrap()
                .tree
                .at_mut(&["address".into()])
                .unwrap()
        }
        let other = "https://page.test/other";
        for (previous, incoming, secret, expected) in [
            (URL, URL, false, "unsubmitted"),
            (URL, other, false, URL),
            (other, URL, false, URL),
            (URL, URL, true, URL),
        ] {
            let (mut shown, _engine) = disconnected();
            let (mut app, mut next) = replacement(&shown);
            send(&mut app, &[resume(ITEM, page_owner())]);
            send(&mut app, &page(ITEM, URL));
            next.receive();
            let old = field(&mut shown);
            old.props.remove("verbatim");
            old.props
                .insert("web_address".into(), Value::text(previous));
            old.props.insert("secret".into(), Value::Bool(secret));
            let fresh = field(&mut next);
            fresh.props.remove("verbatim");
            fresh.props.insert(
                "web_address".into(),
                Value::Opt(Some(Box::new(Value::text(incoming)))),
            );
            assert_eq!(next.resume_page(&mut shown), PageRecovery::Resumed);
            assert_eq!(next.bound_value("address"), Some(Value::text(expected)));
            assert!(
                matches!(sent(&mut app).as_slice(), [ToApp::PageResumed { item }] if item == ITEM)
            );
        }
    }

    #[test]
    fn page_recovery_waits_for_the_old_peer_and_discards_its_last_commands() {
        let (mut app, mut shown, engine) = connected();
        let closed = Rc::new(std::cell::Cell::new(false));
        let watched = Rc::clone(&closed);
        shown.watch_page_peer(move || watched.get());
        let (mut new_host, mut next) = replacement(&shown);
        send(&mut new_host, &[resume(ITEM, page_owner())]);
        send(&mut new_host, &page(ITEM, URL));
        next.receive();
        assert_eq!(next.resume_page(&mut shown), PageRecovery::Waiting);
        assert!(sent(&mut new_host).is_empty());
        assert!(shown.page.borrow().is_some());
        assert!(next.page.borrow().is_none());
        let before = engine.commands().len();
        app.send(wire::encode_batch(&[opening(page_owner(), "reload")]).unwrap())
            .unwrap();
        drop(app);
        closed.set(true);
        shown.receive();
        assert_eq!(engine.commands().len(), before);
        assert_eq!(next.resume_page(&mut shown), PageRecovery::Resumed);
        assert!(matches!(
            sent(&mut new_host).as_slice(),
            [ToApp::PageResumed { .. }]
        ));
    }

    #[test]
    fn page_recovery_a_dead_proposal_never_consumes_the_retained_page() {
        let (mut shown, engine) = disconnected();
        let (mut abandoned, mut pending) = replacement(&shown);
        send(&mut abandoned, &[resume(ITEM, page_owner())]);
        send(&mut abandoned, &page(ITEM, URL));
        pending.receive();
        pending.watch_page_peer(|| true);
        assert_eq!(pending.resume_page(&mut shown), PageRecovery::Refused);
        assert!(sent(&mut abandoned).is_empty());
        assert!(shown.page.borrow().is_some());
        let (mut latest, mut next) = replacement(&shown);
        send(&mut latest, &[resume(ITEM, page_owner())]);
        send(&mut latest, &page(ITEM, URL));
        next.receive();
        assert_eq!(next.resume_page(&mut shown), PageRecovery::Resumed);
        assert_eq!(engine.current_uri().as_deref(), Some(URL));
        assert_eq!(
            next.bound_value("address"),
            Some(Value::text("unsubmitted"))
        );
    }

    #[test]
    fn page_recovery_keeps_the_authors_of_completed_entries_only() {
        use serde_json::json;
        use tilo_webview::{PageActor, PageNavigation, PageReply, PageResourceNote};
        let (mut old, mut shown, engine) = connected();
        let device = "ab".repeat(32);
        let by = page_agent("editor", Some((&device, "Laptop")));
        let author = PageActor::handle(&by.actor).unwrap();
        engine.set_page_data(
            "log",
            json!({
                "entries": [{"seq":7, "actor":author.as_str(), "action":"outline", "ok":true}],
                "waiting":0
            }),
        );
        engine.push_page_reply(Ok(PageReply {
            url: URL.into(),
            message: String::new(),
            outline: None,
            data: None,
            image: None,
            loading: false,
            navigation: PageNavigation::None,
            record: PageResourceNote {
                seq: Some(7),
                ..PageResourceNote::default()
            },
        }));
        old.send(wire::encode_batch(&[opening(by, "outline")]).unwrap())
            .unwrap();
        shown.receive();
        shown.flush();
        shown.flush();
        let reply = old.recv().unwrap().unwrap();
        assert!(
            wire::decode_batch::<ToApp>(&reply)
                .unwrap()
                .iter()
                .any(|m| matches!(m, ToApp::PageAnswer { .. }))
        );
        drop(old);
        shown.receive();
        let (mut app, mut next) = replacement(&shown);
        send(&mut app, &[resume(ITEM, page_owner())]);
        send(&mut app, &page(ITEM, URL));
        next.receive();
        assert_eq!(next.resume_page(&mut shown), PageRecovery::Resumed);
        assert!(matches!(
            sent(&mut app).as_slice(),
            [ToApp::PageResumed { .. }]
        ));
        let log = page_answer(
            &mut app,
            &mut next,
            1,
            Some(page_owner()),
            &json!({"op":"log"}),
        );
        let entry = &log["data"]["entries"][0];
        assert_eq!(entry["actor"], "agent:ada/editor");
        assert_eq!(entry["device"], device);
        assert_eq!(entry["device_name"], "Laptop");
    }

    #[test]
    fn page_recovery_never_changes_person_document_profile_or_replays_a_call() {
        let (mut shown, engine) = disconnected();
        let mut other = page_owner();
        other.actor = tilo_actions::ActionInvoker::person("bea").acting.by;
        let proof = resume(ITEM, page_owner());
        let before = engine.commands().len();
        for (messages, item, url) in [
            (vec![], ITEM, URL),
            (vec![resume(ITEM, other)], ITEM, URL),
            (vec![resume(ITEM, page_agent("agent", None))], ITEM, URL),
            (vec![resume("root-pages/two", page_owner())], ITEM, URL),
            (vec![proof.clone()], "root-pages/two", URL),
            (vec![proof.clone()], ITEM, "https://page.test/other"),
            (vec![proof.clone(), proof.clone()], ITEM, URL),
            (vec![opening(page_owner(), "sign_ins")], ITEM, URL),
            (
                vec![proof.clone(), opening(page_owner(), "private")],
                ITEM,
                URL,
            ),
            (
                vec![proof.clone(), opening(page_owner(), "visitor")],
                ITEM,
                URL,
            ),
            (
                vec![proof.clone(), opening(page_owner(), "account")],
                ITEM,
                URL,
            ),
            (
                vec![proof.clone(), opening(page_owner(), "reload")],
                ITEM,
                URL,
            ),
            (
                vec![
                    proof,
                    ToUi::Page {
                        request_id: 2,
                        request: br#"{"op":"reload"}"#.to_vec(),
                    },
                ],
                ITEM,
                URL,
            ),
        ] {
            let (mut app, mut next) = replacement(&shown);
            send(&mut app, &messages);
            send(&mut app, &page(item, url));
            next.receive();
            next.flush();
            assert_eq!(next.resume_page(&mut shown), PageRecovery::Refused);
            assert!(sent(&mut app).is_empty());
            assert!(next.page.borrow().is_none());
            assert!(shown.page.borrow().is_some());
            assert_eq!(engine.current_uri().as_deref(), Some(URL));
            assert_eq!(engine.commands().len(), before);
        }
        let (_, mut next) = window();
        next.set_app_id(APP);
        assert!(!next.begin_page_recovery(&shown, "root-pages/two".into()));
        next.set_app_id("so.tilo.other");
        assert!(!next.begin_page_recovery(&shown, ITEM.into()));
    }

    #[test]
    fn page_recovery_refuses_a_download_even_after_its_prompt_was_reported() {
        let (mut shown, engine) = disconnected();
        let (mut app, mut next) = replacement(&shown);
        engine.push_event(WebViewEvent::NativeDownloadRequested {
            id: 7,
            url: URL.into(),
            name: "report.txt".into(),
        });
        assert_eq!(crate::page_runner::prompts(&shown.page).len(), 1);
        send(&mut app, &[resume(ITEM, page_owner())]);
        send(&mut app, &page(ITEM, URL));
        next.receive();
        next.flush();
        assert_eq!(next.resume_page(&mut shown), PageRecovery::Refused);
        assert!(shown.page.borrow().is_some());
        assert!(sent(&mut app).is_empty());
    }

    #[test]
    fn page_recovery_rechecks_the_document_and_active_requests_at_handover() {
        for event in [
            WebViewEvent::RendererTerminated,
            WebViewEvent::UriChanged("https://page.test/changed".into()),
            WebViewEvent::FileChooser(tilo_webview::FileChooser {
                id: 4,
                mode: tilo_webview::FileChooserMode::One,
                title: "Upload".into(),
                accept: Vec::new(),
            }),
        ] {
            let (mut shown, engine) = disconnected();
            let (mut app, mut next) = replacement(&shown);
            send(&mut app, &[resume(ITEM, page_owner())]);
            send(&mut app, &page(ITEM, URL));
            next.receive();
            next.flush();
            engine.push_event(event);
            assert_eq!(next.resume_page(&mut shown), PageRecovery::Refused);
            assert!(shown.page.borrow().is_some());
            assert!(sent(&mut app).is_empty());
        }
    }
}

#[test]
fn a_page_reader_sees_the_owners_committed_navigation_without_receiving_control() {
    use serde_json::json;
    use tilo_webview::{PageRequest, WebViewCommand, test_engine::TestEngine};

    let (mut app, mut window) = window();
    let engine = TestEngine::new();
    window
        .page
        .borrow_mut()
        .replace(tilo_page_engine::PageSession::new(engine.clone()));
    let mut reader = page_agent("reader", None);
    reader.access = wire::PageAccess::Inspect;
    let article = "https://paper.example.test/metro";
    let navigate = json!({"op":"navigate", "url":article});
    let opened = page_answer(&mut app, &mut window, 1, Some(page_owner()), &navigate);
    assert_eq!(opened["ok"], true);
    assert_eq!(opened["url"], article);
    let denied = page_answer(
        &mut app,
        &mut window,
        2,
        Some(reader.clone()),
        &json!({"op":"navigate", "url":"https://paper.example.test/sport"}),
    );
    assert_eq!(denied["ok"], false);
    let read = page_answer(
        &mut app,
        &mut window,
        3,
        Some(reader),
        &json!({"op":"outline"}),
    );
    assert_eq!(read["ok"], true);
    assert_eq!(read["url"], article);
    assert!(
        read["outline"]
            .as_str()
            .is_some_and(|text| text.contains(article))
    );
    let commands = engine.commands();
    assert!(matches!(
        commands.as_slice(),
        [
            WebViewCommand::ScopedNavigation { .. },
            WebViewCommand::RequestMediaElement { .. },
            WebViewCommand::Page {
                actor: Some(_),
                request: PageRequest::Outline { .. },
                ..
            }
        ]
    ));
}

#[test]
fn a_page_reader_can_only_inspect_the_outline_changes_fields_and_log() {
    use serde_json::json;
    let (mut app, mut window) = window();
    let engine = tilo_webview::test_engine::TestEngine::new();
    window
        .page
        .borrow_mut()
        .replace(tilo_page_engine::PageSession::new(engine.clone()));
    let mut reader = page_agent("reader", None);
    reader.access = wire::PageAccess::Inspect;
    let mut id = 0_u32;
    for op in ["outline", "changes", "fields", "log"] {
        id = id.saturating_add(1);
        let answer = page_answer(
            &mut app,
            &mut window,
            id,
            Some(reader.clone()),
            &json!({"op":op}),
        );
        assert_eq!(answer["ok"], true, "{op}");
    }
    assert_eq!(engine.commands().len(), 4);
    // A local person asking for a read has the same ceiling as an agent.
    let mut person = page_owner();
    person.access = wire::PageAccess::Inspect;
    for by in [reader, person] {
        for op in [
            "fill",
            "click",
            "navigate",
            "submit",
            "capture",
            "forms",
            "network",
            "console",
            "cancel_download",
            "download_again",
            "reload",
            "private",
            "visitor",
            "answer_permission",
        ] {
            id = id.saturating_add(1);
            let request = json!({
                "op":op,"element":"d1e1","text":"not written","ask_id":7,"allow":true,
                "url":"https://example.test","job":"held","access":"operate","local_owner":true
            });
            let answer = page_answer(&mut app, &mut window, id, Some(by.clone()), &request);
            assert_eq!(answer["ok"], false, "{op}");
        }
    }
    assert_eq!(engine.commands().len(), 4);
    let answer = page_answer(
        &mut app,
        &mut window,
        id.saturating_add(1),
        Some(page_owner()),
        &json!({"op":"fill","element":"d1e1","text":"human edit"}),
    );
    assert_eq!(answer["ok"], true);
    assert_eq!(engine.commands().len(), 5);
}

#[test]
fn a_page_prompt_answer_cannot_operate_the_document() {
    use serde_json::json;
    let (mut app, mut window) = window();
    let engine = tilo_webview::test_engine::TestEngine::new();
    window
        .page
        .borrow_mut()
        .replace(tilo_page_engine::PageSession::new(engine.clone()));
    let mut by = page_agent("reader", None);
    by.access = wire::PageAccess::AnswerPrompt;
    let refused = page_answer(
        &mut app,
        &mut window,
        1,
        Some(by.clone()),
        &json!({"op":"fill","element":"d1e1","text":"extra"}),
    );
    assert_eq!(refused["ok"], false);
    assert!(engine.commands().is_empty());
    let answer = page_answer(
        &mut app,
        &mut window,
        2,
        Some(by),
        &json!({"op":"answer_permission","ask_id":42,"allow":true}),
    );
    assert_eq!(answer["ok"], true);
    assert!(matches!(
        engine.commands().as_slice(),
        [tilo_webview::WebViewCommand::PermissionDecision {
            id: 42,
            allow: true
        }]
    ));
}

#[test]
fn page_requests_use_the_admitted_actor_and_ignore_forged_attribution() {
    use serde_json::json;
    use tilo_webview::{PageActor, WebViewCommand};
    let (mut app, mut window) = window();
    let engine = tilo_webview::test_engine::TestEngine::new();
    window
        .page
        .borrow_mut()
        .replace(tilo_page_engine::PageSession::new(engine.clone()));
    let first = page_agent("author", None);
    let other = page_agent("reviewer", None);
    let request = json!({"op":"changes", "actor":"fake", "by":"fake",
        "device":"forged", "device_name":"forged", "local_owner":true});
    for (id, by) in [
        (1, Some(first.clone())),
        (2, Some(other.clone())),
        (3, Some(first.clone())),
        (4, None),
    ] {
        let answer = page_answer(&mut app, &mut window, id, by, &request);
        assert_eq!(answer["ok"], true);
        assert!(!answer.to_string().contains("forged"));
    }
    let handles = engine
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            WebViewCommand::Page { actor, .. } => Some(actor),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        handles,
        [
            PageActor::handle(&first.actor),
            PageActor::handle(&other.actor),
            PageActor::handle(&first.actor),
            None
        ]
    );
    assert!(handles[0].is_some() && handles[1].is_some());
    assert_ne!(handles[0], handles[1]);
}

#[test]
fn a_pages_fields_and_log_keep_the_device_of_each_action_and_never_a_secret() {
    use serde_json::json;
    use tilo_webview::{
        PageActor, PageNavigation, PageReply, PageRequest, PageResourceNote, WebViewCommand,
    };
    let (mut app, mut window) = window();
    let engine = tilo_webview::test_engine::TestEngine::new();
    window
        .page
        .borrow_mut()
        .replace(tilo_page_engine::PageSession::new(engine.clone()));
    let device = "cd".repeat(32);
    let remote = page_agent("author", Some((&device, "Studio")));
    let local = page_agent("author", None);
    let author = PageActor::handle(&remote.actor).unwrap();
    let stored = json!({"actor":author.as_str(), "device":"untrusted-device-key", "device_name":"untrusted-device-key",
        "seq":3.0,"time_ms":100.5,"action":"fill","ok":true,"secret":true,
        "text":"redact", "values":["redact"], "answers":["redact"]});
    let ordinary =
        json!({"actor":author.as_str(), "seq":4, "time_ms":102.0, "action":"fill", "ok":true});
    engine.set_page_data("log", json!({"entries":[stored, ordinary], "waiting":0}));
    for (id, by) in [(3, remote), (4, local)] {
        engine.push_page_reply(Ok(PageReply {
            url: String::new(),
            message: "Filled".into(),
            outline: None,
            data: None,
            image: None,
            loading: false,
            navigation: PageNavigation::None,
            record: PageResourceNote {
                seq: Some(u64::from(id)),
                ..PageResourceNote::default()
            },
        }));
        let answer = page_answer(
            &mut app,
            &mut window,
            id,
            Some(by),
            &json!({"op":"fill", "element":"d1e4", "text":"example"}),
        );
        assert_eq!(answer["entry"]["operation"], "fill");
        assert_eq!(answer["entry"]["actor"], "agent:ada/author");
        assert_eq!(
            answer["entry"]["device"].as_str(),
            (id == 3).then_some(device.as_str())
        );
        assert!(!answer.to_string().contains("redact"));
    }
    assert!(engine.commands().iter().any(|cmd| matches!(
        cmd,
        WebViewCommand::Page {
            actor: None,
            request: PageRequest::Log { since: 2 },
            ..
        }
    )));
    engine.set_page_data(
        "fields",
        json!({"fields":[
        {"set":{"seq":3, "by":author.as_str(), "device":"untrusted-device-key"}},
        {"set":{"seq":4, "by":author.as_str(), "device":"untrusted-device-key"}},
        {"set":{"seq":3, "by":"someone-else", "device":"untrusted-device-key"}},
        {"set":{"how":"input", "device":"untrusted-device-key"}}
    ], "counts":{"action":2}}),
    );
    let answer = page_answer(
        &mut app,
        &mut window,
        5,
        Some(page_agent("reviewer", None)),
        &json!({"op":"fields"}),
    );
    let fields = &answer["data"]["fields"];
    assert_eq!(fields[0]["set"]["device_name"], "Studio");
    assert_eq!(fields[0]["set"]["by"], "agent:ada/author");
    assert_eq!(fields[1]["set"]["by"], fields[0]["set"]["by"]);
    assert!(fields[1]["set"].get("device").is_none());
    assert!(fields[2]["set"].get("by").is_none());
    assert_eq!(fields[3]["set"], json!({"how":"input"}));
    assert_eq!(answer["data"]["counts"]["actions"], 2);
    assert!(!answer.to_string().contains("untrusted-device-key"));
    let log = page_answer(
        &mut app,
        &mut window,
        6,
        Some(page_agent("reviewer", None)),
        &json!({"op":"log"}),
    );
    assert_eq!(log["data"]["entries"][0]["device"], device);
    assert!(!log.to_string().contains("redact"));
}

#[test]
fn a_private_page_refuses_agents_remote_owners_and_anonymous_calls_before_the_engine() {
    use serde_json::json;
    use tilo_webview::PageActor;
    let (mut app, mut window) = window();
    let engine = tilo_webview::test_engine::TestEngine::new();
    let owner = page_owner();
    let mut away = owner.clone();
    away.local_owner = false;
    away.device = Some(("ab".repeat(32), "Away".into()));
    let private = tilo_page_engine::PageSession::new_private_for(
        engine.clone(),
        std::env::temp_dir().join("tilo-test-no-private-profile"),
        PageActor::handle(&owner.actor),
    );
    window.page.borrow_mut().replace(private);
    engine.set_page_data("fields", json!({"fields":[{"value":"private-text"}]}));
    let mut id = 0_u32;
    for by in [Some(page_agent("helper", None)), Some(away), None] {
        for op in [
            "outline", "changes", "fields", "forms", "log", "history", "capture", "navigate",
            "fill",
        ] {
            id = id.saturating_add(1);
            let answer = page_answer(
                &mut app,
                &mut window,
                id,
                by.clone(),
                &json!({
                    "op":op, "actor":"ada", "local_owner":true, "device":"",
                    "element":"d1e2", "url":"https://example.test", "text":"attempt", "direction":"back"
                }),
            );
            assert_eq!(answer["ok"], false, "{op}");
            assert!(!answer.to_string().contains("private-text"));
        }
    }
    assert!(engine.commands().is_empty());
    let answer = page_answer(
        &mut app,
        &mut window,
        id.saturating_add(1),
        Some(owner),
        &json!({"op":"fields"}),
    );
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["data"]["fields"][0]["value"], "private-text");
}

/// A list that declared ten thousand rows and was given four hundred, scrolled past the rows the
/// app sent: it asks for the rows it shows, once, and then waits. The ask owes the one frame that
/// hands it to the app, and the wait itself owes no frame — nothing on screen changes until the
/// answer arrives, and the answer is what wakes the window. A list that drew every vsync it
/// waited would spin the display for as long as the app took to render a page.
#[test]
fn a_list_waiting_for_rows_asks_for_no_frame_until_the_answer_arrives() {
    let (mut app, mut window) = window();
    let mut list = list_node("list");
    list.props.insert("fill".to_owned(), Value::Float(1.0));
    let mut page = UiNode::empty("page", "page");
    page.children = vec![list];
    let mut scroll = UiNode::empty("scroll", "scroll");
    scroll.children = vec![page];
    let rows = |start: u32, end: u32| ToUi::Rows {
        level: Level::Root,
        list: "list".to_owned(),
        len: 10_000,
        start,
        keys: (start..end).map(|at| format!("row-{at}")).collect(),
        rows: Vec::new(),
    };
    send(
        &mut app,
        &[
            ToUi::Open {
                level: Level::Root,
                target: doc(),
                tree: scroll,
                front: None,
                capture_protected: false,
            },
            // The app knows of ten thousand rows and has rendered the first four hundred.
            rows(0, 400),
        ],
    );
    window.receive();
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let mut harness =
        ui::headless::Driver::new_with_theme(ui::State::new(), Box::new(window), (800, 600), theme);
    harness.relayout();
    // The page's scroller moves past the four hundred rows the app sent.
    let scroller = ui::widget::find_mut::<ui::widget::Scrollable>(harness.root_widget_mut())
        .expect("the page's scroller");
    scroller.set_offset_y(scroller.max_offset_y());
    // The frame mounts the rows there and asks the app for them.
    let _ = harness.poll_frame();
    read_window(&mut harness, AppWindow::flush);
    let asked = sent(&mut app);
    let Some(ToApp::Rows { start, end, .. }) = asked
        .iter()
        .find(|message| matches!(message, ToApp::Rows { .. }))
    else {
        panic!("the list asks for the rows it shows: {asked:?}");
    };
    assert!(
        *start >= 400,
        "the ask reaches past the four hundred rows the app sent: {start}..{end}"
    );
    let (start, end) = (*start, *end);
    // The ask that went out is the last the list holds, and the wait for its answer asks for no
    // frame: the direction of the ask is what changed, and nothing on screen did.
    assert!(
        !read_window(&mut harness, |window| window.owes()),
        "the list owes the app no ask past the one it sent"
    );
    assert!(
        !harness.frame_owed(),
        "the ask owes the frame it already drew, not one for every vsync it waits"
    );
    let _ = harness.poll_frame();
    assert!(!harness.frame_owed(), "the wait for rows asks for no frame");
    // The answer wakes the window: the rows it brings are what the next frame shows.
    send(&mut app, &[rows(start, end)]);
    read_window(&mut harness, AppWindow::receive);
    assert!(
        harness.frame_owed(),
        "the rows that arrived ask for the frame that shows them"
    );
}

mod launch_typing {
    use super::*;

    fn page(id: &str, props: &[(&str, Value)]) -> Vec<ToUi> {
        let record = format!("tl:fiction.journal:{id}");
        let mut messages = bound_page_to("ui.TextInput", props, Value::text(""), &record);
        let ToUi::Open { tree, .. } = &mut messages[0] else {
            panic!("the fixture must open the document first")
        };
        let field = tree.children.remove(0);
        let mut body = UiNode::empty("ui.BlockEditor", "body");
        body.binding = Some(crate::Binding {
            field: Some((record, "story".to_owned())),
            kind: Some("notes.Note".to_owned()),
            name: "Story".to_owned(),
        });
        body.props.insert("bind".to_owned(), Value::text("rich"));
        let mut list = list_node("items");
        list.props.insert(
            "open".to_owned(),
            Value::Ref(ResourceRef {
                id: id.to_owned(),
                ty: "notes.Note".to_owned(),
            }),
        );
        let mut article = UiNode::empty("stack", "article");
        article.children = vec![field, body];
        *tree = shell_node(
            "journal",
            &[],
            vec![("overview", vec![list]), ("content", vec![article])],
        );
        messages.push(ToUi::Bound {
            level: Level::Root,
            key: "body".to_owned(),
            value: Value::Rich(wire::rich::RichText::default()),
            acked: 0,
        });
        messages
    }

    fn queued(app: &mut local::End, harness: &mut ui::headless::Driver) -> Vec<(String, String)> {
        let window = drawn_window(harness);
        assert!(window.failed().is_none(), "{:?}", window.failed());
        let _ = sent(app);
        tilo_ui_base::interaction::handle_waited_input(|| harness.type_text("λ"));
        harness.relayout();
        drawn_window(harness).flush();
        typed_words(&sent(app))
    }

    #[test]
    fn only_a_live_editable_document_receives_the_key() {
        for (props, accepts) in [
            (vec![], true),
            (vec![("secret", Value::Bool(true))], false),
            (vec![("enabled", Value::Bool(false))], false),
            (vec![("read_only", Value::Bool(true))], false),
        ] {
            let (mut app, mut harness) = drawn(&page("entry/a", &props));
            drawn_window(&mut harness).set_app_id("fiction.journal");
            let edits = queued(&mut app, &mut harness);
            if accepts {
                assert_eq!(edits, [("field".to_owned(), "λ".to_owned())]);
            } else {
                assert!(edits.is_empty(), "{props:?}: {edits:?}");
                assert!(drawn_window(&mut harness).focused_field().is_none());
            }
        }
    }

    #[test]
    fn reused_editor_does_not_inherit_the_key() {
        let (mut app, mut harness) = drawn(&page("entry/a", &[]));
        drawn_window(&mut harness).set_app_id("fiction.journal");
        send(&mut app, &page("entry/b", &[]));
        drawn_window(&mut harness).receive();
        harness.relayout();
        assert!(queued(&mut app, &mut harness).is_empty());
        assert!(queued(&mut app, &mut harness).is_empty());
        send(
            &mut app,
            &[ToUi::Focus {
                key: Some("field".to_owned()),
            }],
        );
        drawn_window(&mut harness).receive();
        harness.relayout();
        harness.relayout();
        drawn_window(&mut harness).flush();
        assert!(typed_words(&sent(&mut app)).is_empty());
        harness.type_text("p");
        drawn_window(&mut harness).flush();
        assert_eq!(
            typed_words(&sent(&mut app)),
            [("field".to_owned(), "p".to_owned())]
        );
    }
    #[test]
    fn ambiguous_unrelated_and_hidden_editors_are_not_launch_targets() {
        for case in [
            "two", "other", "hidden", "password", "app", "root", "binding",
        ] {
            let mut messages = page("entry/a", &[]);
            let ToUi::Open { tree, .. } = &mut messages[0] else {
                panic!("the fixture must open the document first")
            };
            let article = &mut tree.children[1].children[0];
            if case == "two" {
                let mut other = article.children[0].clone();
                other.key = "other".to_owned();
                article.children.push(other);
            } else if case == "other" {
                article.children[1].binding.as_mut().unwrap().field =
                    Some(("tl:fiction.journal:entry/b".to_owned(), "story".to_owned()));
            }
            let (mut app, mut harness) = drawn(&messages);
            let window = drawn_window(&mut harness);
            window.set_app_id("fiction.journal");
            if case == "app" {
                window.set_app_id("fiction.other");
                window.set_app_id("fiction.journal");
            } else if case == "root" || case == "binding" {
                let ToUi::Open { tree, target, .. } = &mut messages[0] else {
                    panic!("the fixture must open the document first")
                };
                if case == "root" {
                    target.id = "different-root".to_owned();
                } else {
                    tree.children[1].children[0].children[0]
                        .binding
                        .as_mut()
                        .unwrap()
                        .field
                        .as_mut()
                        .unwrap()
                        .1 = "other".to_owned();
                }
                send(&mut app, &messages);
                drawn_window(&mut harness).receive();
                harness.relayout();
            } else if case == "password" {
                let field =
                    tilo_ui_base::widget::find_test_id_mut(window.body.as_mut(), "field").unwrap();
                tilo_ui_base::widget::find_mut::<tilo_ui_controls::widget::TextInput>(field)
                    .unwrap()
                    .set_kind(tilo_ui_controls::widget::TextInputKind::Password);
            } else if case == "hidden" {
                harness.resize((180, 16)).unwrap();
                let window = drawn_window(&mut harness);
                assert!(!visible_editor(
                    window.body.as_ref(),
                    "field",
                    window.body.get_rect()
                ));
            }
            assert!(queued(&mut app, &mut harness).is_empty(), "{case}");
            assert!(
                drawn_window(&mut harness).focused_field().is_none(),
                "{case}"
            );
            // A later focus on a new document must not collect the rejected key.
            let mut next = page("entry/b", &[]);
            next.push(ToUi::Focus {
                key: Some("field".to_owned()),
            });
            send(&mut app, &next);
            drawn_window(&mut harness).receive();
            harness.relayout();
            harness.relayout();
            drawn_window(&mut harness).flush();
            assert!(
                typed_words(&sent(&mut app)).is_empty(),
                "late focus: {case}"
            );
        }
    }

    #[test]
    fn a_switch_in_the_middle_of_a_burst_stops_the_tail() {
        let (mut app, mut harness) = drawn(&page("entry/a", &[]));
        drawn_window(&mut harness).set_app_id("fiction.journal");
        assert_eq!(
            queued(&mut app, &mut harness),
            [("field".to_owned(), "λ".to_owned())]
        );
        send(&mut app, &page("entry/b", &[]));
        drawn_window(&mut harness).receive();
        harness.relayout();
        assert!(queued(&mut app, &mut harness).is_empty());
        harness.click_named("field").expect("the new field");
        harness.type_text("m");
        drawn_window(&mut harness).flush();
        assert_eq!(
            typed_words(&sent(&mut app)),
            [("field".to_owned(), "m".to_owned())]
        );
    }
}

#[track_caller]
fn row_editor(harness: &mut ui::headless::Driver) -> &ui::widget::TextInput {
    let field =
        tilo_ui_base::widget::find_test_id(drawn_window(harness).body.as_ref(), "field").unwrap();
    assert!(field.is_focused());
    field.as_any().unwrap().downcast_ref().unwrap()
}

fn editing_row() -> (local::End, ui::headless::Driver, UiNode) {
    editing_row_with_button(false)
}

fn editing_row_with_button(live: bool) -> (local::End, ui::headless::Driver, UiNode) {
    let mut list = list_node("list");
    list.props.insert("fill".into(), Value::Float(1.0));
    let mut tree = UiNode::empty("stack", "root");
    tree.children.push(list);
    let mut input = bound_page("ui.TextInput", &[], Value::text(""));
    let ToUi::Open { tree: body, .. } = &mut input[0] else {
        panic!("the bound page opens its field first");
    };
    body.children[0]
        .events
        .insert("submit".into(), wire::Event::default());
    let mut row = UiNode::empty(&kind("ListItem"), "rows/a");
    row.props.insert("author".into(), row_author("Ada", None));
    row.children.push(body.clone());
    let mut other = UiNode::empty(&kind("ListItem"), "rows/b");
    let mut label = UiNode::empty(&kind("ListRow"), "other");
    label.props.insert("title".into(), Value::text("Other"));
    if live {
        label = header_button("other", "Other", "");
    }
    other.children.push(label);
    let (mut app, mut harness) = drawn(&[
        ToUi::Open {
            level: Level::Root,
            target: doc(),
            tree,
            front: None,
            capture_protected: false,
        },
        ToUi::Rows {
            level: Level::Root,
            list: "list".into(),
            len: 2,
            start: 0,
            keys: vec![row.key.clone(), other.key.clone()],
            rows: vec![row.clone(), other],
        },
        input.remove(1),
    ]);
    harness.click_named("field").unwrap();
    harness.relayout();
    row_editor(&mut harness);
    harness.type_text("abc");
    drawn_window(&mut harness).flush();
    harness.relayout();
    assert_eq!(row_editor(&mut harness).value(), "abc");
    harness.key("ArrowLeft");
    assert_eq!(
        row_editor(&mut harness).selection_anchor_focus_or_caret(),
        (2, 2)
    );
    sent(&mut app);
    (app, harness, row)
}

fn update_editing_row(
    app: &mut local::End,
    harness: &mut ui::headless::Driver,
    change: wire::RowChange,
) {
    send(
        app,
        &[ToUi::RowsChanged {
            level: Level::Root,
            list: "list".into(),
            len: 2,
            changes: vec![change],
        }],
    );
    drawn_window(harness).receive();
    assert!(
        drawn_window(harness).failed().is_none(),
        "{:?}",
        drawn_window(harness).failed()
    );
    harness.relayout();
}

#[test]
fn typing_in_a_retained_row_survives_repeated_row_updates() {
    for resend in [false, true] {
        let (mut app, mut harness, row) = editing_row();
        for _ in 0..2 {
            if resend {
                update_editing_row(
                    &mut app,
                    &mut harness,
                    wire::RowChange::Changed {
                        row: Box::new(row.clone()),
                    },
                );
            } else {
                harness.relayout();
            }
            assert_eq!(
                row_editor(&mut harness).selection_anchor_focus_or_caret(),
                (2, 2)
            );
        }
        harness.type_text("X");
        drawn_window(&mut harness).flush();
        assert_eq!(row_editor(&mut harness).value(), "abXc");
        let told = sent(&mut app);
        assert_eq!(typed_words(&told), [("field".to_owned(), "X".to_owned())]);
        assert!(
            told.iter()
                .any(|event| matches!(event,ToApp::Splice{at:2,delete:0,shown,..} if shown=="abc"))
        );
    }
}

#[test]
fn a_reordered_editor_keeps_selection_and_composition_on_refresh() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut app, mut harness, mut row) = editing_row();
    harness.key("Shift+ArrowLeft");
    assert_eq!(
        row_editor(&mut harness).selection_anchor_focus_or_caret(),
        (2, 1)
    );
    update_editing_row(
        &mut app,
        &mut harness,
        wire::RowChange::Moved { from: 0, to: 1 },
    );
    assert_eq!(
        row_editor(&mut harness).selection_anchor_focus_or_caret(),
        (2, 1)
    );
    row.props.insert(
        "author".into(),
        row_author("Ada", Some(ui::headless::FIXTURE_PICTURE)),
    );
    update_editing_row(
        &mut app,
        &mut harness,
        wire::RowChange::Changed {
            row: Box::new(row.clone()),
        },
    );
    assert_eq!(
        row_editor(&mut harness).selection_anchor_focus_or_caret(),
        (2, 1)
    );
    harness.send(&ui::winit::event::WindowEvent::Ime(
        ui::winit::event::Ime::Preedit("に".into(), None),
    ));
    assert!(row_editor(&mut harness).is_composing());
    update_editing_row(
        &mut app,
        &mut harness,
        wire::RowChange::Changed { row: Box::new(row) },
    );
    assert!(row_editor(&mut harness).is_composing());
    harness.commit_text("に");
    drawn_window(&mut harness).flush();
    assert_eq!(row_editor(&mut harness).value(), "aにc");
    assert_eq!(
        typed_words(&sent(&mut app)),
        [("field".to_owned(), "に".to_owned())]
    );
}

fn row_author(name: &str, picture: Option<&str>) -> Value {
    Value::Actor(wire::Actor {
        id: tilo_actions::Actor::Member(tilo_actions::MemberId::person(name)),
        name: name.to_owned(),
        picture: picture.map(str::to_owned),
        hue: None,
    })
}

#[test]
fn a_pending_submit_cannot_follow_a_different_row_owner_or_editor() {
    for change in ["picture", "author", "editor", "reuse", "new", "move"] {
        let (mut app, mut harness, mut row) = editing_row();
        harness.key("Enter");
        match change {
            "editor" => {
                row.children[0].children[0].binding.as_mut().unwrap().field =
                    Some(("other".to_owned(), "title".to_owned()));
            }
            "author" => {
                row.props.insert("author".into(), row_author("Bo", None));
            }
            _ => {
                row.props.insert(
                    "author".into(),
                    row_author("Ada", Some(ui::headless::FIXTURE_PICTURE)),
                );
            }
        }
        match change {
            "move" => update_editing_row(
                &mut app,
                &mut harness,
                wire::RowChange::Moved { from: 0, to: 1 },
            ),
            "reuse" => {
                send(
                    &mut app,
                    &[ToUi::RowsChanged {
                        level: Level::Root,
                        list: "list".into(),
                        len: 2,
                        changes: vec![
                            wire::RowChange::Removed { index: 0 },
                            wire::RowChange::Inserted {
                                index: 0,
                                key: row.key.clone(),
                            },
                            wire::RowChange::Changed { row: Box::new(row) },
                        ],
                    }],
                );
                drawn_window(&mut harness).receive();
            }
            "new" => {
                row.key = "rows/c".into();
                send(
                    &mut app,
                    &[ToUi::Rows {
                        level: Level::Root,
                        list: "list".into(),
                        len: 2,
                        start: 0,
                        keys: vec![row.key.clone()],
                        rows: vec![row],
                    }],
                );
                drawn_window(&mut harness).receive();
            }
            _ => update_editing_row(
                &mut app,
                &mut harness,
                wire::RowChange::Changed { row: Box::new(row) },
            ),
        }
        assert!(drawn_window(&mut harness).failed().is_none());
        drawn_window(&mut harness).flush();
        let told = sent(&mut app);
        let submits: Vec<_> = told
            .iter()
            .filter(|m| matches!(m,ToApp::Fire{event,..} if event=="submit"))
            .collect();
        if matches!(change, "picture" | "move") {
            assert!(
                matches!(submits.as_slice(),[ToApp::Fire{level:Level::Root,key,value:Some(Value::Text(text)),..}] if key=="field" && text=="abc"),
                "{change}: {told:?}"
            );
        } else {
            assert!(submits.is_empty(), "{change}: {told:?}");
        }
    }
}

#[test]
fn a_reused_field_does_not_inherit_another_authors_composition() {
    let (mut app, mut harness, mut row) = editing_row();
    harness.send(&ui::winit::event::WindowEvent::Ime(
        ui::winit::event::Ime::Preedit("に".into(), None),
    ));
    assert!(row_editor(&mut harness).is_composing());
    row.props.insert("author".into(), row_author("Bo", None));
    update_editing_row(
        &mut app,
        &mut harness,
        wire::RowChange::Changed { row: Box::new(row) },
    );
    let field =
        tilo_ui_base::widget::find_test_id(drawn_window(&mut harness).body.as_ref(), "field")
            .unwrap();
    assert!(
        !field
            .as_any()
            .unwrap()
            .downcast_ref::<ui::widget::TextInput>()
            .unwrap()
            .is_composing()
    );
    drawn_window(&mut harness).flush();
    assert!(typed_words(&sent(&mut app)).is_empty());
}

#[test]
fn retired_named_press_does_not_await_a_missing_receipt() {
    let mut stuck = Vec::new();
    for reuse in [false, true] {
        let (mut app, mut harness, mut row) = editing_row_with_button(true);
        let base = drawn_window(&mut harness).fired;
        assert!(!drawn_window(&mut harness).presses_unanswered());
        harness.key("Enter");
        let view = drawn_window(&mut harness);
        view.take_events();
        assert_eq!(view.fired, base + 1);
        assert!(view.presses_unanswered());
        view.act(UiEvent::Press("other".into()));
        view.take_events();
        assert_eq!(view.fired, base + 2);
        let mut changes = vec![wire::RowChange::Removed { index: 0 }];
        if reuse {
            row.props.insert("author".into(), row_author("Bo", None));
            changes.push(wire::RowChange::Inserted {
                index: 0,
                key: row.key.clone(),
            });
            changes.push(wire::RowChange::Changed { row: Box::new(row) });
        }
        send(
            &mut app,
            &[ToUi::RowsChanged {
                level: Level::Root,
                list: "list".into(),
                len: if reuse { 2 } else { 1 },
                changes,
            }],
        );
        view.receive();
        assert!(view.answer_awaited());
        for n in 1..=2 {
            if n == 2 {
                harness.relayout();
                drawn_window(&mut harness).act(UiEvent::Press("other".into()));
            }
            let view = drawn_window(&mut harness);
            view.flush();
            let messages = sent(&mut app);
            let mut fires = messages.iter().filter(|m| matches!(m, ToApp::Fire { .. }));
            assert!(
                matches!(fires.next(), Some(ToApp::Fire { key, event, .. }) if key == "other" && event == "press")
            );
            assert!(fires.next().is_none());
            assert!(view.presses_unanswered());
            let previous = base + n - 1;
            send(&mut app, &[ToUi::Took { fired: previous }]);
            view.receive();
            assert!(view.answer_awaited());
            send(&mut app, &[ToUi::Took { fired: base + n }]);
            view.receive();
            if view.presses_unanswered() || view.answer_awaited() {
                stuck.push((reuse, n));
            }
            view.flush();
            assert!(
                !sent(&mut app)
                    .iter()
                    .any(|m| matches!(m, ToApp::Fire { .. }))
            );
            assert!(view.failed().is_none());
        }
    }
    assert!(stuck.is_empty(), "unanswered after retirement: {stuck:?}");
}

#[test]
fn search_receipt_does_not_answer_a_later_row_press() {
    use ui::widget::Queryable;
    let (mut app, mut view) = window();
    let mut page = searching_list_page(1);
    let ToUi::Rows { rows, .. } = &mut page[1] else {
        panic!("the search fixture supplies its rows")
    };
    rows[0].children.push(header_button("other", "Other", ""));
    send(&mut app, &page);
    view.receive();
    view.query_opened();
    view.set_query_text("a");
    view.act(UiEvent::Press("other".into()));
    view.flush();
    let fires: Vec<_> = sent(&mut app)
        .into_iter()
        .filter_map(|message| match message {
            ToApp::Fire { key, event, .. } => Some((key, event)),
            _ => None,
        })
        .collect();
    assert_eq!(
        fires,
        [
            ("shell".into(), "search".into()),
            ("other".into(), "press".into())
        ]
    );
    send(&mut app, &[ToUi::Took { fired: 1 }]);
    view.receive();
    assert!(view.answer_awaited(), "search answered the row press");
    send(&mut app, &[ToUi::Took { fired: 2 }]);
    view.receive();
    assert!(!view.presses_unanswered());
}

#[test]
fn navigation_withdrawal_keeps_live_press_receipts() {
    let (mut app, mut harness, mut row) = editing_row_with_button(true);
    let view = drawn_window(&mut harness);
    let base = view.fired;
    view.act(UiEvent::Press("other".into()));
    view.flush();
    assert_other_only(&mut app);
    send(&mut app, &[ToUi::Took { fired: base + 1 }]);
    view.receive();
    assert!(!view.presses_unanswered());

    let mut next = doc();
    next.id = "another".into();
    view.act(UiEvent::Open(next));
    for _ in 0..2 {
        view.act(UiEvent::Fire("field".into(), "submit".into(), None, None));
    }
    view.act(UiEvent::Press("other".into()));
    view.take_events();
    assert_eq!(view.fired, base + 4);
    assert!(view.navigation_pending());
    row.props.insert("author".into(), row_author("Bo", None));
    send(
        &mut app,
        &[
            ToUi::Patch {
                level: Level::Root,
                patches: vec![wire::Patch::SetProp {
                    path: vec!["list".into()],
                    name: "chosen".into(),
                    value: Some(Value::List(Vec::new())),
                }],
            },
            ToUi::RowsChanged {
                level: Level::Root,
                list: "list".into(),
                len: 2,
                changes: vec![
                    wire::RowChange::Removed { index: 0 },
                    wire::RowChange::Inserted {
                        index: 0,
                        key: row.key.clone(),
                    },
                    wire::RowChange::Changed { row: Box::new(row) },
                ],
            },
        ],
    );
    view.receive();
    assert!(!view.navigation_pending());
    assert!(view.failed().is_none());
    view.flush();
    assert_other_only(&mut app);
    assert_eq!(view.took, base + 1);
    assert!(view.answer_awaited());
    send(&mut app, &[ToUi::Took { fired: base + 2 }]);
    view.receive();
    assert!(
        !view.presses_unanswered(),
        "retired submit still outstanding"
    );
    assert!(!view.answer_awaited());
    harness.relayout();
    drawn_window(&mut harness).flush();
    let after = sent(&mut app);
    assert!(!after.iter().any(|m| matches!(m, ToApp::Fire { .. })));
    assert!(typed_words(&after).is_empty());

    harness.click_named("field").unwrap();
    harness.relayout();
    harness.send(&ui::winit::event::WindowEvent::Ime(
        ui::winit::event::Ime::Preedit("に".into(), None),
    ));
    assert!(row_editor(&mut harness).is_composing());
    harness.commit_text("に");
    drawn_window(&mut harness).flush();
    let committed = sent(&mut app);
    assert_eq!(typed_words(&committed), [("field".into(), "に".into())]);
    assert!(!committed.iter().any(|m| matches!(m, ToApp::Fire { .. })));
}

fn assert_other_only(app: &mut local::End) {
    let mut count = 0_usize;
    for message in sent(app) {
        match message {
            ToApp::Fire { key, event, .. } => {
                assert_eq!(key, "other");
                assert_eq!(event, "press");
                count = count.saturating_add(1);
            }
            ToApp::Open { .. } | ToApp::OpenReference { .. } | ToApp::Back | ToApp::Resend => {
                panic!("unexpected navigation or resend");
            }
            _ => {}
        }
    }
    assert_eq!(count, 1);
}
