//! Inline hosted-window tests extracted from `hosted.rs` so helpers can be shared across split binaries.

use super::*;

#[test]
fn keys_typed_right_after_new_note_land_in_the_new_notes_title_whenever_the_host_answers() {
    new_notes_take_the_keys_typed_right_after_new_note(Session::notes());
}

#[test]
fn keys_typed_right_after_new_note_land_in_the_new_notes_title_in_the_live_window() {
    new_notes_take_the_keys_typed_right_after_new_note(Session::live_notes());
}

#[test]
fn keys_typed_after_each_of_several_presses_land_in_their_own_note() {
    keys_typed_after_each_of_several_presses_land_in_the_note_that_press_made(Session::notes());
}

#[test]
fn keys_typed_after_each_of_several_presses_land_in_their_own_note_in_the_live_window() {
    keys_typed_after_each_of_several_presses_land_in_the_note_that_press_made(Session::live_notes());
}

#[test]
fn clicking_a_notes_title_takes_the_keyboard_from_its_body_in_the_live_window() {
    let mut session = Session::live_notes();
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    for round in 1..=2_u8 {
        // Each round clicks elsewhere in the fields, past their text: two clicks at one place
        // count as a double click, which selects a word.
        let shift = 40.0 * f64::from(round);
        let body = session.body();
        session.window.click_at(body.0 + shift, body.1);
        session.window.type_text("Body");
        session.settle();
        let title = session.field("title");
        session.window.click_at(title.0 + shift, title.1);
        session.window.type_text("XY");
        session.settle();
        let titles = session.titles();
        let wanted = "XY".repeat(usize::from(round));
        assert!(
            titles.len() == 1 && titles[0].contains(&wanted),
            "round {round}: the keys went to the title the person clicked: {titles:?}"
        );
        let body = format!("{:?}", session.field_value("body"));
        assert!(
            body.contains(&"Body".repeat(usize::from(round))) && !body.contains("XY"),
            "round {round}: and none on into the body: {body}"
        );
    }
}

#[test]
fn who_edited_a_page_reads_as_the_name_the_member_list_calls_them_never_their_key() {
    // The person's id is their key, as a real workspace's ids are.
    let ada = "95522b97c3d1e0f4a7b8c9d0e1f2a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4";
    let bus = Rc::new(tilolang_process::testing::Bus::default());
    bus.member(ui::tilo_actions::MemberId::person(ada), "Ada");
    let route = RouteSpec::app("so.tilo.lang.signed", uuid::Uuid::new_v4());
    let mut session = Session::on_bus(&bus, &route, spec_of(&route, ada));
    let root = session
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::root_tree)
        .expect("the page is shown");
    let key = find(&root, &|node| {
        matches!(node.props.get("placeholder"), Some(tilo_app_window::Value::Text(p)) if p == "Title")
    })
    .unwrap_or_else(|| panic!("the page has its title field: {root:#?}"))
    .key
    .clone();
    let rect = widget_by_id(session.window.root(), &key)
        .expect("the title field is laid out")
        .get_rect();
    session.window.click_at(rect.center().x, rect.center().y);
    // Each letter is a change of the document: the page reads the one that named them the editor.
    session.window.type_text("Plan");
    session.settle();
    // The workspace renames the person: the page follows.
    bus.member(ui::tilo_actions::MemberId::person(ada), "Ada Lovelace");
    session.settle();
    let shown = session.shown();
    assert!(
        shown.iter().any(|text| text == "Edited by Ada Lovelace"),
        "the page names who edited it as the member list does: {shown:?}"
    );
    assert!(
        !shown.iter().any(|text| text.contains("95522b97c3d1")),
        "nothing shows the person's key: {shown:?}"
    );
}

/// The person types in a note's body, presses New note in its column's header row and types
/// the new note's title, quicker than the window reads its input: each key lands where it was
/// typed, the ones before the press in the old note and the ones after it in the new note's
/// title.
#[test]
fn a_new_note_press_runs_between_the_keys_before_and_after_it_and_typing_after_it_where_the_keyboard_was_follows_into_what_it_opens()
 {
    ui::window_toolbar::set_hosted(true);
    let mut session = Session::live_notes();
    press_between_the_keys(&mut session);
    let first = note_row(&mut session, "First");
    session.window.click_at(first.0, first.1);
    session.settle();
    assert_eq!(open_note(&mut session), ("First".into(), "Body".into()));
}

#[test]
fn a_new_note_press_runs_between_the_keys_before_and_after_it_from_a_rich_body_too() {
    ui::window_toolbar::set_hosted(true);
    let mut session = Session::live_rich();
    press_between_the_keys(&mut session);
}

/// With the keyboard in a note's body, New note pressed in the header row, run by the host
/// while the next keys reach the window, and the new note's title typed: the keys go to the new
/// note's title, never its body, round after round.
#[test]
fn after_a_new_note_press_from_the_body_typing_goes_to_the_new_notes_title() {
    ui::window_toolbar::set_hosted(true);
    for notebook in 0..4 {
        typing_after_a_press_from_the_body_goes_to_the_new_notes_title(
            Session::live_notes(),
            notebook,
        );
    }
}

#[test]
fn after_a_new_note_press_from_a_rich_body_typing_goes_to_the_new_notes_title() {
    ui::window_toolbar::set_hosted(true);
    for notebook in 0..4 {
        typing_after_a_press_from_the_body_goes_to_the_new_notes_title(
            Session::live_rich(),
            notebook,
        );
    }
}

#[test]
fn enter_in_a_new_notes_title_moves_the_keyboard_to_its_body() {
    enter_in_a_new_notes_title_moves_to_its_body(Session::notes());
}

#[test]
fn enter_in_a_new_notes_title_moves_the_keyboard_to_its_body_in_the_live_window() {
    enter_in_a_new_notes_title_moves_to_its_body(Session::live_notes());
}

/// The window is made by the component shown before its document and taken over by the one the
/// document opens, which closes the first. What its instance sends from then on (a change another
/// writer made at the document's origin, an undo) wakes the component running the window: the
/// window shows it then, not whenever something else wakes it.
#[test]
fn what_the_instance_sends_wakes_the_component_that_took_the_window_over() {
    use tilo_process_services::wake::WakeScope;
    use tilo_render_protocol::patch::Transport as _;

    fn woken(scope: &mut WakeScope) -> std::sync::mpsc::Receiver<()> {
        let (woke, woken) = std::sync::mpsc::channel();
        scope
            .bind(move |_| {
                let _ = woke.send(());
            })
            .unwrap();
        woken
    }

    let (ours, theirs) = Channel::pair().unwrap();
    // The component shown before the document makes the window, its patch connection at hand.
    let mut opening = WakeScope::new();
    let _opening_woken = woken(&mut opening);
    let mut window = {
        let _entry = opening.enter();
        HostedWindow::over(theirs)
    };
    // The document opened: the component it opens takes the window over and closes the first.
    let mut running = WakeScope::new();
    let running_woken = woken(&mut running);
    drop(opening);
    {
        let _entry = running.enter();
        Widget::update(&mut window, &(), &());
    }
    // The instance sends what changed; the window's component is woken to show it.
    let mut instance = ChannelTransport::new(ours).unwrap();
    let nothing: [tilo_render_protocol::patch::ToUi; 0] = [];
    instance
        .send(tilo_render_protocol::patch::encode_batch(&nothing).unwrap())
        .unwrap();
    assert!(
        running_woken
            .recv_timeout(std::time::Duration::from_secs(10))
            .is_ok(),
        "what the instance sent did not wake the component running the window"
    );
    {
        let _entry = running.enter();
        assert!(
            Widget::update(&mut window, &(), &()),
            "the window took nothing in"
        );
    }
    // Woken again for what it sends next: the watch waits again once the window took it.
    instance
        .send(tilo_render_protocol::patch::encode_batch(&nothing).unwrap())
        .unwrap();
    assert!(
        running_woken
            .recv_timeout(std::time::Duration::from_secs(10))
            .is_ok(),
        "the next thing the instance sent did not wake the window"
    );
}

#[test]
fn typing_in_a_title_is_undone_and_redone_in_the_frame_harness() {
    typing_in_a_title_is_undone_and_redone(Session::notes());
}

#[test]
fn typing_in_a_title_is_undone_and_redone_in_the_live_window() {
    typing_in_a_title_is_undone_and_redone(Session::live_notes());
}

/// A note's body is a document: Markdown typed into it is the structure the moment it closes
/// (`# `, `- `, `[ ] `, `**`), and what the app keeps are the document's paragraphs, with no
/// markers left in the text.
#[test]
fn a_rich_body_is_a_document_and_markdown_typed_into_it_becomes_its_paragraphs() {
    use tilo_render_protocol::patch::rich::{Attr, Mark as RichMark};
    let mut session = Session::live_rich();
    new_note(&mut session, "Groceries");
    let enter = ui::winit::keyboard::NamedKey::Enter;
    session.window.type_text("# Plan");
    session.window.press_key(enter);
    session.settle();
    session.window.type_text("- milk");
    // Enter continues the list; Enter on the empty item after it leaves it.
    for _ in 0..2 {
        session.window.press_key(enter);
        session.settle();
    }
    session.window.type_text("[ ] coffee");
    for _ in 0..2 {
        session.window.press_key(enter);
        session.settle();
    }
    session.window.type_text("**bold**");
    session.settle();
    let blocks = match session.field_value("body") {
        Some(tilo_app_window::Value::Rich(rich)) => rich.blocks,
        other => panic!("a rich body: {other:?}"),
    };
    let written: Vec<(&str, &str)> = blocks
        .iter()
        .map(|block| (block.kind.as_str(), block.text.as_str()))
        .collect();
    assert_eq!(
        written,
        [
            ("heading", "Plan"),
            ("list_item", "milk"),
            ("list_item", "coffee"),
            ("paragraph", "bold"),
        ],
        "each marker is the structure, not text"
    );
    assert_eq!(
        blocks[0].attrs.get("level"),
        Some(&Attr::Int(1)),
        "a first-level heading"
    );
    assert_eq!(
        blocks[2].attrs.get("checked"),
        Some(&Attr::Bool(false)),
        "a checklist with its box empty"
    );
    assert_eq!(
        blocks[3].marks,
        [RichMark {
            start: 0,
            end: 4,
            name: "strong".into(),
            value: Attr::Bool(true),
        }],
        "the closing `**` made the run bold"
    );
}

/// A document typed one marker after another stays on the page's level: a list item, a task or a
/// quote typed after leaving a list does not nest one deeper for each line, and every block
/// paints inside the rect the layout gave it — a stack that ends short of its editor cuts the
/// text it paints.
#[test]
fn a_document_typed_after_a_list_stays_on_the_page_level_and_fills_its_editor() {
    let mut session = Session::rich();
    new_note(&mut session, "Errands");
    let enter = ui::winit::keyboard::NamedKey::Enter;
    for line in [
        "# Errands",
        "- milk",
        "- eggs",
        "[ ] coffee",
        "> Ask whether Tuesday morning works",
        "```rust",
    ] {
        session.window.type_text(line);
        session.settle();
        session.window.press_key(enter);
        session.settle();
        // A list, a checklist and a quote each take the Enter on their empty line after them.
        if matches!(line.chars().next(), Some('-' | '[' | '>')) {
            session.window.press_key(enter);
            session.settle();
        }
    }
    session.window.type_text("fn main() {}");
    session.settle();
    let blocks = match session.field_value("body") {
        Some(tilo_app_window::Value::Rich(rich)) => rich.blocks,
        other => panic!("a rich body: {other:?}"),
    };
    let int_attr = |block: &tilo_render_protocol::patch::rich::Block, name: &str| match block
        .attrs
        .get(name)
    {
        Some(tilo_render_protocol::patch::rich::Attr::Int(value)) => Some(*value),
        _ => None,
    };
    let written: Vec<(&str, Option<i64>)> = blocks
        .iter()
        .map(|block| (block.kind.as_str(), int_attr(block, "level")))
        .collect();
    assert_eq!(
        written,
        [
            ("heading", Some(1)),
            ("list_item", Some(0)),
            ("list_item", Some(0)),
            ("list_item", Some(0)),
            ("quote", None),
            ("paragraph", None),
        ],
        "each marker starts its block on the page, not inside the list above it"
    );
    assert!(
        blocks
            .iter()
            .all(|block| int_attr(block, "nesting").is_none()),
        "no block carries a level from the list before it: {blocks:?}"
    );
    assert!(
        matches!(
            blocks.last().map(|block| block.attrs.get("code")),
            Some(Some(tilo_render_protocol::patch::rich::Attr::Bool(true)))
        ),
        "the fence made a code block: {blocks:?}"
    );
    let (editor, rects) = session
        .window
        .harness()
        .widget_mut::<ui::rich_edit::BlockEditor>()
        .map(|editor| {
            let rects: Vec<ui::kurbo::Rect> = editor
                .blocks()
                .iter()
                .map(|block| block.line.get_rect())
                .collect();
            (editor.get_rect(), rects)
        })
        .expect("the body is the block editor");
    assert_eq!(rects.len(), 6, "one rect per block");
    let list_level = rects[1].x0;
    assert!(
        rects.iter().all(|rect| rect.x0 <= list_level),
        "no block starts right of a top-level list item's line, so a quote or a code block \
         typed after the list sits on the page and not inside it: {rects:?}"
    );
    assert!(
        rects.windows(2).all(|pair| pair[0].y1 <= pair[1].y0 + 0.5),
        "no block is drawn over the one after it: {rects:?}"
    );
    assert!(
        rects
            .iter()
            .all(|rect| rect.y0 >= editor.y0 - 0.5 && rect.y1 <= editor.y1 + 0.5),
        "every block sits inside the editor: {editor:?} {rects:?}"
    );
    assert!(
        (editor.y1 - rects.last().expect("the last block").y1).abs() < 0.5,
        "the blocks fill the editor: the height each block got is the height its text took"
    );
}

/// What a note's body was written as comes back when its note is opened again: the document is
/// the field's value, kept in the document, not a draft the window holds.
#[test]
fn a_rich_body_comes_back_as_its_document_when_its_note_is_opened_again() {
    let mut session = Session::live_rich();
    new_note(&mut session, "Groceries");
    session.window.type_text("# Plan");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    session.window.type_text("- milk");
    session.settle();
    new_note(&mut session, "Other");
    let row = note_row(&mut session, "Groceries");
    session.window.click_at(row.0, row.1);
    session.settle();
    let (title, body) = open_note(&mut session);
    assert_eq!(title, "Groceries");
    assert_eq!(body, "Plan\nmilk", "the document as it was written");
    let kinds: Vec<String> = match session.field_value("body") {
        Some(tilo_app_window::Value::Rich(rich)) => {
            rich.blocks.iter().map(|block| block.kind.clone()).collect()
        }
        other => panic!("a rich body: {other:?}"),
    };
    assert_eq!(kinds, ["heading", "list_item"]);
}

#[test]
fn a_typed_heading_prefix_is_a_heading_undo_puts_back_in_the_live_window() {
    a_typed_heading_prefix_is_a_heading_undo_puts_back();
}

#[test]
fn a_typed_heading_prefix_is_a_heading_undo_puts_back_in_the_frame_harness() {
    let mut session = Session::rich();
    new_note(&mut session, "Groceries");
    session.window.type_text("##");
    session.settle();
    session.window.type_text(" ");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("heading".to_owned(), String::new())]
    );
    assert_eq!(heading_level(&mut session, 0), Some(2));
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("paragraph".to_owned(), "##".to_owned())]
    );
}

/// The format menu's Ctrl+Alt+2 makes the line the person is in a heading, over writing that is
/// already there, and Ctrl+Alt+0 makes it body text again: the document keeps the line's kind,
/// and its words are never moved.
#[test]
fn the_heading_chord_makes_the_line_a_heading_and_body_text_again() {
    let mut session = Session::live_rich();
    new_note(&mut session, "Groceries");
    session.window.type_text("Plan");
    session.settle();
    session.window.chord(&["ctrl", "alt"], "2");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("heading".to_owned(), "Plan".to_owned())]
    );
    assert_eq!(heading_level(&mut session, 0), Some(2));
    session.window.chord(&["ctrl", "alt"], "0");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("paragraph".to_owned(), "Plan".to_owned())],
        "Ctrl+Alt+0 is the way back to body text"
    );
}

/// The document editor as captured, when shots are asked for with `TILO_RICHBODY_SHOTS`: a
/// relative directory is under the build's target directory, where a remote builder hands it
/// back.
#[test]
fn shots() {
    let Some(dir) = std::env::var_os("TILO_RICHBODY_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) if dir.is_relative() => std::path::PathBuf::from(target).join(dir),
        _ => dir,
    };
    std::fs::create_dir_all(&dir).unwrap();
    let _settled = ui::motion::testing::settled();
    for (shade, theme) in [("light", ui::Theme::light()), ("dark", ui::Theme::dark())] {
        let mut session = Session::rich();
        session.window.harness().set_theme(theme);
        new_note(&mut session, "Saturday");
        let enter = ui::winit::keyboard::NamedKey::Enter;
        // Typed as a person types it: Markdown markers become the document's blocks.
        let enter_again = |session: &mut Session| {
            session.window.press_key(enter);
            session.settle();
        };
        for line in [
            "# Errands",
            "- milk",
            "- eggs",
            "[ ] coffee",
            "> Ask whether Tuesday morning works",
            "```rust",
        ] {
            session.window.type_text(line);
            session.settle();
            enter_again(&mut session);
            // A list, a checklist and a quote each need the Enter on their empty line after
            // them to end and start the next block the person wants.
            if matches!(line.chars().next(), Some('-' | '[' | '>')) {
                enter_again(&mut session);
            }
        }
        session.window.type_text("fn main() {}");
        session.settle();
        session
            .window
            .harness()
            .render_png(&dir.join(format!("rich-body-{shade}.png")));
    }
}

/// A task checked off through the host: the mark the window draws fills over frames on its way
/// to marked, and the task ends checked. The frames are the window's own, the click is a
/// person's, and the change comes back through the host's patch connection.
#[test]
fn a_task_checked_off_through_the_host_fills_its_box_over_frames() {
    use tilo_process_services::time::testing::with_monotonic_time;
    use ui::winit::keyboard::NamedKey;

    let mut session = Session::new(TASKS, "ada");
    // A task, added through the entry the window shows.
    let mut entries = Vec::new();
    named(session.window.root(), "New task", &mut entries);
    let entry = *entries.first().expect("the inbox shows its entry");
    session.window.click_at(entry.center().x, entry.center().y);
    session.window.type_text("Water the plants");
    session.window.press_key(NamedKey::Enter);
    session.settle();

    // Opened: the task's own window has the box that stays checked, where a list row's closes
    // the row out of the list.
    let mut rows = Vec::new();
    named(session.window.root(), "Water the plants", &mut rows);
    let row = *rows.last().expect("the inbox shows the task");
    session.window.click_at(row.center().x, row.center().y);
    session.settle();

    let mut found = Vec::new();
    boxes(session.window.root(), &mut found);
    let (boxed, marked) = *found.first().expect("the task's window shows its box");
    assert!(!marked, "the task starts open");

    let start = tilo_process_services::time::Instant::now();
    let rest = session.window.harness().render_rgba();
    let was = pixels_of(&rest, boxed);

    let pressed = start + tilo_process_services::time::Duration::from_millis(100);
    with_monotonic_time(pressed, || {
        session.window.click_at(boxed.center().x, boxed.center().y);
    });
    let mut series = Vec::new();
    for step in 1..=40 {
        let at = pressed + tilo_process_services::time::Duration::from_millis(16 * step);
        let pixels = with_monotonic_time(at, || {
            session.host.turn();
            session.window.frame();
            session.window.harness().render_rgba()
        });
        series.push(apart(&pixels_of(&pixels, boxed), &was));
        let moving = session
            .window
            .harness()
            .frame_schedule()
            .needs_animation_frame;
        if series.len() > 2 && !moving {
            break;
        }
    }

    let mut after = Vec::new();
    boxes(session.window.root(), &mut after);
    assert_eq!(
        after.first().map(|(_, marked)| *marked),
        Some(true),
        "the task is checked"
    );

    let settled = series.last().copied().unwrap_or_default();
    assert!(settled > 0.02, "the box changed: the frames say {series:?}");
    let between = series
        .iter()
        .filter(|at| **at > settled * 0.05 && **at < settled * 0.95)
        .count();
    assert!(
        between >= 2,
        "the mark fills over frames rather than landing at once: the frames say {series:?}"
    );
    assert!(
        series
            .iter()
            .rev()
            .take(3)
            .all(|at| (*at - settled).abs() < settled * 0.05),
        "it settles: the frames say {series:?}"
    );
}

/// A task is a row once its title is committed: the window's bar offers one "New task", and
/// pressing it leaves the person in the list's entry rather than making a nameless row.
#[test]
fn a_new_task_is_the_lists_entry_not_a_row_of_its_empty_title() {
    let mut session = Session::tasks();
    let tree = session
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::root_tree)
        .expect("the window has a tree");
    let adds = buttons_named(&tree, "New task");
    assert_eq!(
        adds.len(),
        1,
        "the window's bar holds the one New task: {adds:?}"
    );
    // Pressing it there leaves the person in the list's entry, which is how a task is added.
    let (x, y) = shown_at(&mut session, "New task");
    session.window.click_at(x, y);
    session.settle();
    assert!(
        session.titles().is_empty(),
        "nothing is made for a task nobody has named"
    );

    let mut found = Vec::new();
    named(session.window.root(), "New task", &mut found);
    let field = *found.last().expect("the window ends in its entry");
    session.window.click_at(field.center().x, field.center().y);
    session.settle();
    assert!(
        session.titles().is_empty(),
        "nothing is made for a task nobody has named"
    );
}

/// The list's entry, from a draft to a task and back: the window's primary action takes the
/// person to the entry and makes nothing; a draft nobody commits leaves no row and writes nothing;
/// Enter on Today's list makes one task due today, which stands in that list, and clears the entry;
/// and Undo takes the create back whole.
#[test]
fn the_lists_entry_makes_a_task_only_on_enter_where_it_stands_and_undo_takes_it_back() {
    use ui::winit::keyboard::NamedKey;
    let mut session = Session::tasks();
    let before = written(&session);
    session.window.chord(&["ctrl"], "n");
    session.settle();
    assert!(
        session.titles().is_empty(),
        "the key makes no task on its own"
    );
    assert_eq!(entry(&mut session), "", "the entry starts empty");
    session.window.type_text("Water the plants");
    session.settle();
    assert_eq!(entry(&mut session), "Water the plants");
    assert!(
        session.titles().is_empty(),
        "what is typed is a draft, not a row"
    );
    session.window.press_key(NamedKey::Escape);
    session.settle();
    assert_eq!(entry(&mut session), "", "Escape empties the entry");

    // Leaving it empties it: the click goes to the place the person came from.
    let (x, y) = shown_at(&mut session, "Inbox");
    session.window.click_at(x, y);
    session.settle();
    assert!(session.titles().is_empty(), "no task was made");
    assert_eq!(written(&session), before, "and nothing was written");

    let (x, y) = place_at(&mut session, "Today");
    session.window.click_at(x, y);
    session.settle();
    assert!(session.titles().is_empty(), "Today starts empty");
    session.window.chord(&["ctrl"], "n");
    session.settle();
    session.window.type_text("Call the bank");
    session.window.press_key(NamedKey::Enter);
    session.settle();
    assert_eq!(
        session.titles(),
        ["Call the bank"],
        "a task added on Today is due today, so it stands in that list"
    );
    assert_eq!(entry(&mut session), "", "the entry clears for the next one");

    // The person's Undo: the window's key, which the document answers.
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert!(
        session.titles().is_empty(),
        "undo removes the task the entry made"
    );
    assert_eq!(entry(&mut session), "", "and leaves the entry empty");
}

/// A word typed into a note's rich body one key a frame, each key a press the person's device
/// signed and so written under a call of its own, is one step of theirs: one undo takes the whole
/// word back, and a redo brings it back.
#[test]
fn a_word_of_signed_keys_in_a_rich_body_is_one_undo() {
    let _settled = ui::motion::testing::settled();
    let bus = Rc::new(tilolang_process::testing::Bus::default());
    let route = RouteSpec::app(RICHBODY, uuid::Uuid::new_v4());
    let workspace = route.cluster_id.to_string();
    let spec = spec_of(&route, "ada");
    let mut session = Session::on_bus_window(&bus, &route, spec, move |mut hosted| {
        hosted.sign_presses(Box::new(move |press| {
            let call = signed_press((&workspace, RICHBODY), press);
            let ada = ui::tilo_actions::Actor::member(ui::tilo_actions::MemberId::person("ada"));
            Some((
                serde_json::to_vec(&call).ok()?,
                serde_json::to_string(&ada).ok()?,
            ))
        }));
        Window::in_harness(hosted)
    });
    new_note(&mut session, "Errands");
    let body = |session: &mut Session| -> String {
        session.settle();
        body_blocks(session)
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    for key in "later".chars() {
        session.window.type_text(&key.to_string());
        session.settle();
    }
    assert_eq!(body(&mut session), "later");
    session.window.chord(&["ctrl"], "z");
    assert_eq!(
        body(&mut session),
        "",
        "one undo takes back every key of the word, each a call of its own"
    );
    session.window.chord(&["ctrl", "shift"], "z");
    assert_eq!(body(&mut session), "later", "and a redo brings it all back");
}

/// An action the person runs from the window's palette, and their undo, are theirs as much as a
/// press of a control: each is carried out, in the frame after the one it came in, under the call
/// their device signed for it, so what it writes is theirs and not the app's shared process's.
#[test]
fn a_palette_action_and_an_undo_run_under_the_call_the_person_signed() {
    use std::cell::RefCell;
    let _settled = ui::motion::testing::settled();
    let bus = Rc::new(tilolang_process::testing::Bus::default());
    bus.workspace().writes_as_process_of(TASKS);
    let route = RouteSpec::app(TASKS, uuid::Uuid::new_v4());
    let workspace = route.cluster_id.to_string();
    // What each signed call was signed for, by its invocation.
    let acts = Rc::new(RefCell::new(Vec::<(
        String,
        serde_json::Map<String, serde_json::Value>,
    )>::new()));
    let signed = Rc::clone(&acts);
    let spec = spec_of(&route, "ada");
    let mut session = Session::on_bus_window(&bus, &route, spec, move |mut hosted| {
        hosted.sign_presses(Box::new(move |press| {
            let call = signed_press((&workspace, TASKS), press);
            signed.borrow_mut().push((
                call.signed.statement().invocation.0.to_string(),
                press.clone(),
            ));
            let ada = ui::tilo_actions::Actor::member(ui::tilo_actions::MemberId::person("ada"));
            Some((
                serde_json::to_vec(&call).ok()?,
                serde_json::to_string(&ada).ok()?,
            ))
        }));
        Window::in_harness(hosted)
    });
    // The writes made under a call the person signed for `what` (the act's key: `invoke` for
    // the palette, `form` for what its form collected, `step` for an undo).
    let signed_for = |from: usize, what: &[&str]| -> usize {
        let acts = acts.borrow();
        bus.workspace().written()[from..]
            .iter()
            .filter(|stamp| {
                stamp.signed.as_deref().is_some_and(|call| {
                    call.signed.statement().invocation.0.to_string() == stamp.invocation
                })
            })
            .filter(|stamp| {
                acts.iter().any(|(invocation, act)| {
                    *invocation == stamp.invocation && what.iter().any(|key| act.contains_key(*key))
                })
            })
            .count()
    };

    let add = |session: &mut Session, title: &str| {
        choose(session, "New task");
        session.window.type_text(title);
        session
            .window
            .press_key(ui::winit::keyboard::NamedKey::Enter);
        session.settle();
    };
    // The window's undo takes back the task just added, in the frame after the one it was asked
    // in.
    add(&mut session, "Call the bank");
    let before = bus.workspace().written().len();
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert!(
        signed_for(before, &["step"]) > 0,
        "the undo is written under the call the person signed for it: {:?}",
        bus.workspace().written()[before..].to_vec()
    );

    // Complete, run from the palette on the opened task, runs in the frame after the one it was
    // asked in too.
    add(&mut session, "Water the plants");
    let (x, y) = shown_at(&mut session, "Water the plants");
    session.window.click_at(x, y);
    session.settle();
    let before = bus.workspace().written().len();
    choose(&mut session, "Complete");
    assert!(
        signed_for(before, &["invoke"]) > 0,
        "the palette's Complete is written under the call the person signed for it: {:?}",
        bus.workspace().written()[before..].to_vec()
    );
    // Each press made the call its act was signed for: the two tasks the form added, with the
    // titles its field showed, and the palette's Complete with what it was given there.
    let made = presses_make_their_signed_calls(&session);
    assert!(
        made.len() >= 3,
        "the form's two adds and the palette's Complete are presses of the calls signed: {made:?}"
    );
}

#[test]
fn the_windows_command_palette_offers_the_apps_actions_with_their_keys() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::tasks();
    // A task's own commands are offered where the list shows one: the window's entry makes it,
    // and opening it offers what acts on it.
    choose(&mut session, "New task");
    session.window.type_text("Water the plants");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    let (x, y) = shown_at(&mut session, "Water the plants");
    session.window.click_at(x, y);
    session.settle();
    // What the app publishes for this window is what the window offers: the labels people
    // read, and the keys the app gives its actions. A command the view answers every question
    // of reads plainly: a task is made by one action, which the list's entry fills, and a task
    // the row names is deleted by another, so neither asks for anything with an ellipsis.
    let actions = offered(&mut session);
    let labels: Vec<&str> = actions.iter().map(|(label, _)| label.as_str()).collect();
    assert!(labels.contains(&"New task"), "{labels:?}");
    let key = |label: &str| {
        actions
            .iter()
            .find(|(offered, _)| offered == label)
            .unwrap_or_else(|| panic!("{label} is offered: {labels:?}"))
            .1
            .clone()
    };
    assert_eq!(key("New task").as_deref(), Some("Ctrl+n"));
    assert_eq!(key("Delete").as_deref(), Some("delete"));

    // The window's own palette lists them, as a native app window's does.
    let listed: Vec<(String, Option<String>)> = session
        .window
        .harness()
        .resources()
        .into_iter()
        .filter(|resource| resource.id.0.starts_with("tl:so.tilo.tasks:"))
        .flat_map(|resource| resource.actions)
        .map(|action| (action.label.clone(), action.state.shortcut.clone()))
        .collect();
    assert!(
        listed.contains(&("New task".to_owned(), Some("Ctrl+n".to_owned()))),
        "{listed:?}"
    );
    // A session's palette builds each action row from that same published state, and paints a
    // declared key as the platform's keycaps: the app's keys are caps, not free text.
    let platform = ui::PlatformConventions::new(ui::Platform::Linux);
    let mut row = |label: &str| {
        let resources = session.window.harness().resources();
        let (resource, action) = resources
            .iter()
            .filter(|resource| resource.id.0.starts_with("tl:so.tilo.tasks:"))
            .find_map(|resource| {
                resource
                    .actions
                    .iter()
                    .find(|action| action.label == label)
                    .map(|action| (resource, action))
            })
            .unwrap_or_else(|| panic!("{label} is published"));
        ui::CommandEntry::from_flat_action(&ui::tilo_actions::FlatAction {
            key: format!("{}\u{1f}{}", resource.id.as_str(), action.id),
            resource_id: resource.id.clone(),
            resource_kind: resource.kind.clone(),
            resource_label: resource.label.clone(),
            resource_presentation: None,
            action,
            depth: 0,
        })
    };
    let new_task = row("New task");
    assert_eq!(
        new_task.keybinding_label(platform).as_deref(),
        Some("Ctrl+N")
    );
    assert_eq!(
        row("Delete").keybinding_label(platform).as_deref(),
        Some("Delete")
    );
    session
        .window
        .open_search(ui::widget::search_request::SearchRequest::this_app().with_query("New task"));
    session.settle();
    assert!(
        session.window.harness().palette_shown(),
        "the palette shows"
    );
    let shown: Vec<String> = session
        .window
        .harness()
        .a11y_nodes()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect();
    assert!(
        shown.iter().any(|label| label.contains("New task")),
        "{shown:?}"
    );
}

#[test]
fn a_window_given_the_keyboard_before_its_instance_answered_types_into_its_field() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::opened(FIELDBOX, "ada", Window::live);
    // The shell gives a window the keyboard as it maps it, before what its instance sends has
    // arrived: the field the window starts in once it does takes what the person types. (A
    // list's entry is no such field: the keyboard stays with the window's shortcuts.)
    if let Window::Live(app) = &mut session.window {
        Window::live_input(app, ui::winit::event::WindowEvent::Focused(true));
    }
    session.settle();
    session.window.type_text("Water the plants");
    session.settle();
    assert_eq!(
        session.field_value("title"),
        Some(tilo_app_window::Value::Text("Water the plants".to_owned()))
    );
}

#[test]
fn a_chosen_action_runs_at_the_app_and_the_task_offers_its_own() {
    use ui::winit::keyboard::NamedKey;
    let _settled = ui::motion::testing::settled();
    let mut session = Session::live_tasks();
    // The app's New task is the list's entry: choosing it in the window's palette puts the
    // keyboard there, and what is typed and committed is the task the app makes. Opened, that
    // task offers its own actions with their key.
    choose(&mut session, "New task");
    session.window.type_text("Water the plants");
    session.window.press_key(NamedKey::Enter);
    session.settle();
    let (x, y) = shown_at(&mut session, "Water the plants");
    session.window.click_at(x, y);
    session.settle();
    let actions = offered(&mut session);
    let complete = actions
        .iter()
        .find(|(label, _)| label == "Complete")
        .expect("the opened task offers Complete");
    assert_eq!(complete.1.as_deref(), Some("Ctrl+enter"));

    assert!(
        !the_opened_tasks_box_is_checked(&mut session),
        "the task starts unchecked"
    );
    // Running it there checks the task off at the app: the task's page, opened beside the list
    // and on the same document the palette wrote, shows its box checked. (Today lists what is
    // left to do, so the finished task leaves the list itself.)
    choose(&mut session, "Complete");
    assert!(
        task_in_workspace(&session, "Water the plants", true),
        "Complete marked the task done in the workspace"
    );
    assert!(
        the_opened_tasks_box_is_checked(&mut session),
        "the task the palette ran Complete on shows checked"
    );
    // And what the window offers of the task follows it: a finished task is opened again, never
    // finished a second time, at the same key.
    let actions = offered(&mut session);
    let reopen = actions
        .iter()
        .find(|(label, _)| label == "Reopen")
        .unwrap_or_else(|| panic!("the finished task offers Reopen: {actions:?}"));
    assert_eq!(reopen.1.as_deref(), Some("Ctrl+enter"));
    assert!(
        !actions.iter().any(|(label, _)| label == "Complete"),
        "the finished task is no longer offered Complete: {actions:?}"
    );
}

/// The window's command palette as captured, when shots are asked for with
/// `TILO_PALETTE_SHOTS`: a relative directory is under the build's target directory, where a
/// remote builder hands it back.
#[test]
fn palette_shots() {
    let Some(dir) = std::env::var_os("TILO_PALETTE_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) if dir.is_relative() => std::path::PathBuf::from(target).join(dir),
        _ => dir,
    };
    std::fs::create_dir_all(&dir).unwrap();
    let _settled = ui::motion::testing::settled();
    for (shade, theme) in [("light", ui::Theme::light()), ("dark", ui::Theme::dark())] {
        for (what, query) in [("palette", ""), ("palette-search", "new")] {
            let mut session = Session::tasks();
            session.window.harness().set_theme(theme.clone());
            let request = ui::widget::search_request::SearchRequest::this_app();
            let request = if query.is_empty() {
                request
            } else {
                request.with_query(query)
            };
            session.window.open_search(request);
            session.settle();
            session
                .window
                .harness()
                .render_png(&dir.join(format!("{what}-{shade}.png")));
            // What the palette reads row by row, for a check that cannot look at the image.
            let labels: Vec<String> = session
                .window
                .harness()
                .a11y_nodes()
                .into_iter()
                .filter_map(|(_, node)| node.label().map(str::to_owned))
                .collect();
            std::fs::write(dir.join(format!("{what}-{shade}.txt")), labels.join("\n")).unwrap();
        }
    }
}

#[test]
fn the_windows_palette_lists_the_apps_own_resources_and_actions() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::tasks();
    session.settle();
    let conventions = ui::PlatformConventions::default();
    an_empty_windows_palette_lists_what_a_person_can_do_now(&mut session, conventions);
    an_open_tasks_palette_lists_what_the_task_lets_a_person_do(&mut session, conventions);
}

/// A header's button for an action that cannot run now stands disabled, and says why: the
/// requirement it does not meet is the reason the person reads, beside the name it announces.
#[test]
fn a_header_button_for_an_action_that_cannot_run_is_disabled_with_its_reason() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::tasks();
    session.settle();
    let view = session.hosted().view().expect("the window is connected");
    let tree = view.root_tree().expect("the window has a tree");
    let buttons = tree.of_kind("ui.Button");
    let button = |label: &str| {
        buttons
            .iter()
            .find(|button| {
                button.props.get("label") == Some(&tilo_app_window::Value::Text(label.to_owned()))
            })
            .unwrap_or_else(|| panic!("the header holds {label}"))
    };
    let clear = button("Delete finished tasks");
    assert_eq!(
        clear.props.get("enabled"),
        Some(&tilo_app_window::Value::Bool(false)),
        "nothing is finished, so Delete finished tasks is disabled"
    );
    assert_eq!(
        clear.props.get("description"),
        Some(&tilo_app_window::Value::Text(
            "Nothing is finished yet".to_owned()
        )),
        "and it says why"
    );
    let new_task = buttons
        .iter()
        .find(|button| {
            button.props.get("label") == Some(&tilo_app_window::Value::Text("New task".to_owned()))
        })
        .expect("the bar holds the window's primary, New task");
    assert_eq!(
        new_task.props.get("role"),
        Some(&tilo_app_window::Value::Text("primary".to_owned())),
        "the window's primary action, drawn once in its bar"
    );
    // Pressed with nothing typed, it leaves the person in the list's entry rather than making
    // a task nobody named.
    let (x, y) = shown_at(&mut session, "New task");
    session.window.click_at(x, y);
    session.settle();
    assert!(
        session.titles().is_empty(),
        "the bar's New task makes no task nobody typed"
    );
}

/// A task's box is a checkbox of its own, named for what pressing it does, and a click where it
/// is drawn marks the task done: a change the workspace takes, decided against the package's
/// surface as a session's workspace decides it.
#[test]
fn a_click_on_a_tasks_box_marks_it_done() {
    let _settled = ui::motion::testing::settled();
    let surface = package(package_of(TASKS))
        .surface()
        .expect("the package has a surface");
    collab_types::app_surface::register_package(TASKS, &surface);
    let mut session = live_task("Water the plants");
    let (_, shown) = session
        .window
        .node_named("Mark Water the plants done")
        .expect("the row's box");
    assert_eq!(shown.role(), ui::accesskit::Role::CheckBox);
    assert_eq!(
        shown.toggled(),
        Some(ui::accesskit::Toggled::False),
        "it starts open"
    );
    let rect = shown.bounds().expect("the box is laid out");
    session.window.click_at(
        f64::midpoint(rect.x0, rect.x1),
        f64::midpoint(rect.y0, rect.y1),
    );
    session.settle();
    assert!(
        task_in_workspace(&session, "Water the plants", true),
        "the click marked the task done in the workspace"
    );
}

/// What a tool and a screen reader reach of a task by name in the window a window process runs,
/// as the shell lists its controls: its row's menu, and its box, which marks it done.
#[test]
fn a_tool_opens_a_tasks_menu_and_marks_it_done_by_its_box() {
    use ui::winit::keyboard::NamedKey;
    let _settled = ui::motion::testing::settled();
    let mut session = live_task("Water the plants");
    let offered_now = controls_of(session.window.app());
    assert!(
        offered_now
            .iter()
            .any(|name| name == "Mark Water the plants done"),
        "the window offers the task's box by name: {offered_now:?}"
    );

    session.window.show_context_menu("Water the plants");
    session.settle();
    let menu = controls_of(session.window.app());
    assert!(
        menu.iter().any(|name| name == "Open as page"),
        "the row's menu opens where the row stands: {menu:?}"
    );
    session.window.press_key(NamedKey::Escape);
    session.settle();

    session.window.press_named("Mark Water the plants done");
    session.settle();
    assert!(
        task_in_workspace(&session, "Water the plants", true),
        "the box marked the task done"
    );
}

#[test]
fn a_window_whose_app_connection_ended_settles_on_its_error_state() {
    tilo_app_window::i18n::ensure();
    let (app, window) = Channel::pair().expect("a patch connection");
    drop(app);
    let window = HostedWindow::over(window);
    let mut harness = Driver::new(ui::State::new(), Box::new(window), VIEWPORT);
    harness.relayout();
    assert_eq!(
        harness.take_skip_report(),
        None,
        "the frame after the app's connection ended lays out"
    );
    let words = ui::a11y::texts(harness.root_widget());
    for key in ["tilolang-disconnected", "tilolang-reopen"] {
        assert!(
            words.contains(&tilo_app_window::i18n::t(key)),
            "a disconnected window explains how to recover: {words:?}"
        );
    }
}

/// A pointer press on New note is the person's own: the call it makes names their press, so it
/// runs as they chose it, never asked about first, and the note it made opens.
#[test]
fn a_pointer_press_on_new_note_is_the_persons_and_opens_what_it_made() {
    let mut session = Session::notes();
    session.settle();
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the press is the person's, never asked about"
    );
    session.window.type_text("Proven");
    session.settle();
    assert_eq!(session.titles(), ["Proven"]);
}

/// Enter on the focused New note control is the person's press too: a keyboard activation makes
/// the same call as a pointer press, and it opens the note it made.
#[test]
fn a_keyboard_activation_of_new_note_is_the_persons_and_opens_what_it_made() {
    let mut session = Session::notes();
    session.settle();
    let plus = session.window.node_named("New note").expect("New note").0;
    session.window.a11y_action(plus, &ui::a11y::Action::Focus);
    session.settle();
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the key is the person's press, never asked about"
    );
    session.window.type_text("Keyboard");
    session.settle();
    assert_eq!(session.titles(), ["Keyboard"]);
}

/// The app's New note key, typed in a note's title, is the person's press of New note: it runs as
/// they chose it, never asked about first, and what they type next is the title of the note it
/// made.
#[test]
fn the_new_note_shortcut_is_the_persons_press_and_opens_what_it_made() {
    let mut session = Session::notes();
    session.settle();
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    session.window.type_text("First");
    session.settle();
    session.window.chord(&["ctrl"], "n");
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the shortcut is the person's press, never asked about"
    );
    session.window.type_text("Chord");
    session.settle();
    let mut titles = session.titles();
    titles.sort();
    assert_eq!(titles, ["Chord", "First"]);
}

/// A call the window makes as no press of the person's — an assistive activation, a program's —
/// inherits nothing from the real press just before it on the same thread: it is kept asked, and
/// runs only once the person says yes.
#[test]
fn a_call_after_a_real_press_inherits_no_press() {
    let mut session = Session::notes();
    session.settle();
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    // Right after the real press, before a frame settles it: a call no input routed to a control.
    let new_note = session.window.node_named("New note").expect("New note").0;
    session
        .window
        .a11y_action(new_note, &ui::a11y::Action::Activate);
    session.settle();
    assert_eq!(
        session.allow_asked(),
        1,
        "the activation is no press of the person's, and is asked"
    );
}
