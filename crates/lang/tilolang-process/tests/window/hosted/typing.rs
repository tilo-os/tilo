//! A person's typing into a bound field: every letter is written to the workspace as the app takes
//! it, and one undo takes the burst back.

use super::*;
use tilolang_tilo::runtime::Value;
use tilolang_tilo::runtime::value::ResourceRef;

/// The note the person typed into last: the last of the notebook's notes, as the store reads it.
fn last_note(session: &Session) -> ResourceRef {
    let host = session.instance_host();
    let notebook = host.root_of(NOTES).expect("the notebook");
    let notes = host
        .runtime()
        .read(&notebook, "notes")
        .expect("the notebook lists its notes");
    let Value::List(items) = notes else {
        panic!("a collection: {notes:?}");
    };
    items
        .into_iter()
        .rev()
        .find_map(|item| match item {
            Value::Ref(note) => Some(std::rc::Rc::unwrap_or_clone(note.target)),
            _ => None,
        })
        .expect("the note the person made")
}

/// The versions of the note the person types into, oldest first.
fn versions(session: &Session) -> Vec<tilolang_tilo::runtime::store::Version> {
    session
        .instance_host()
        .store()
        .versions(&last_note(session))
        .expect("the note's history")
}

/// The steps the note's versions fold into, oldest first, each holding the versions one act of
/// the person's made: the versions of one gesture are the keystrokes of one burst.
fn steps(session: &Session) -> Vec<usize> {
    let mut steps: Vec<usize> = Vec::new();
    let mut previous: Option<tilolang_tilo::runtime::store::Version> = None;
    for version in versions(session) {
        // The rule the store's history folds by: one run, one gesture or one invocation is one
        // act, and changes naming none of them fold beside one another when one person made them.
        let same = previous.as_ref().is_some_and(|last| {
            let one = |last: &Option<String>, now: &Option<String>| last.is_some() && last == now;
            let one_run = last
                .run
                .as_ref()
                .zip(version.run.as_ref())
                .is_some_and(|(last, now)| last.id == now.id);
            let no_act = |version: &tilolang_tilo::runtime::store::Version| {
                version.run.is_none() && version.gesture.is_none() && version.invocation.is_none()
            };
            one_run
                || one(&last.gesture, &version.gesture)
                || one(&last.invocation, &version.invocation)
                || (no_act(last)
                    && no_act(&version)
                    && last.who.is_some()
                    && last.who == version.who)
        });
        match steps.last_mut() {
            Some(step) if same => *step = step.saturating_add(1),
            _ => steps.push(1),
        }
        previous = Some(version);
    }
    steps
}

/// How many acts of the person the note's History counts: the window's History says so under the
/// entry, so a burst of any number of letters counts as one of them. The keyboard goes back to the
/// body after, where the person types on.
fn history_acts(session: &mut Session) -> usize {
    let page = session.history_shown();
    let body = session.body();
    session.window.click_at(body.0, body.1);
    session.settle();
    page.iter()
        .find_map(|text| {
            text.strip_suffix(" changes")
                .and_then(|count| count.parse::<usize>().ok())
                .or_else(|| (text == "1 change").then_some(1))
        })
        .unwrap_or_else(|| panic!("the note's History counts what was done to it: {page:?}"))
}

/// "+", a title typed, and a click in the body: the note is made, its title is a burst of its own,
/// and the keyboard stands where a person types next.
fn new_note_with_title(session: &mut Session, title: &str) {
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    session.window.type_text(title);
    session.settle();
    let body = session.body();
    session.window.click_at(body.0, body.1);
    session.settle();
}

/// The keyboard moved to the note's title: what a person clicking it does, and what ends the burst
/// their typing in the body is.
fn click_title(session: &mut Session) {
    let title = session.field("title");
    session.window.click_at(title.0, title.1);
    session.settle();
}

/// Twenty keystrokes into a note's body are written as the app takes them — the letters that
/// arrived together are one write of what they changed, so nothing typed waits in memory for more
/// — and one step of the person's: one entry in History, and one undo takes the whole burst back.
fn typing_a_body_is_one_step_of_however_many_letters(mut session: Session) {
    new_note_with_title(&mut session, "Groceries");
    let before = versions(&session).len();
    let acts = history_acts(&mut session);
    let steps_before = steps(&session).len();
    session.window.type_text("twenty characters in");
    session.settle();
    let written = versions(&session).len().saturating_sub(before);
    assert!(
        (1..="twenty characters in".len()).contains(&written),
        "the letters are written as the app takes them, at most one write each: {written}"
    );
    assert_eq!(
        body_text(&mut session).trim_end(),
        "twenty characters in",
        "the person sees every letter at once"
    );
    let steps_typed = steps(&session);
    assert_eq!(
        steps_typed.len(),
        steps_before + 1,
        "the burst is one step of the person's: {steps_typed:?}"
    );
    assert_eq!(
        steps_typed.last().copied(),
        Some(written),
        "the one step holds every write of the burst: {steps_typed:?}"
    );
    assert_eq!(
        history_acts(&mut session),
        acts + 1,
        "History counts the burst as one act, not one per letter"
    );
    click_title(&mut session);
    assert_eq!(
        body_text(&mut session).trim_end(),
        "twenty characters in",
        "what the person typed is the note's body"
    );
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        body_text(&mut session).trim_end(),
        "",
        "one undo takes the whole burst back"
    );
    session.window.chord(&["ctrl", "shift"], "Z");
    session.settle();
    assert_eq!(
        body_text(&mut session).trim_end(),
        "twenty characters in",
        "one redo brings it back"
    );
}

#[test]
fn typing_a_body_is_one_step_of_however_many_letters_in_the_frame_harness() {
    typing_a_body_is_one_step_of_however_many_letters(Session::notes());
}

#[test]
fn typing_a_body_is_one_step_of_however_many_letters_in_the_live_window() {
    typing_a_body_is_one_step_of_however_many_letters(Session::live_notes());
}

/// A pause in the typing ends the burst: what is typed after it is a step of its own, and each
/// undo takes back one burst.
fn a_pause_ends_the_burst_the_person_is_typing(mut session: Session) {
    new_note_with_title(&mut session, "Groceries");
    // A pause a test can cross: the window's frames between two bursts are longer than this.
    session
        .instance_host()
        .store()
        .set_edit_pause(std::time::Duration::from_millis(200));
    let steps_before = steps(&session).len();
    session.window.type_text("milk");
    session.settle();
    let steps_typed = steps(&session);
    assert_eq!(
        steps_typed.len(),
        steps_before + 1,
        "the burst is one step: {steps_typed:?}"
    );
    std::thread::sleep(std::time::Duration::from_millis(400));
    session.window.type_text(" and eggs");
    session.settle();
    let steps_typed = steps(&session);
    assert_eq!(
        steps_typed.len(),
        steps_before + 2,
        "what is typed after the pause is a step of its own: {steps_typed:?}"
    );
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        body_text(&mut session).trim_end(),
        "milk",
        "undo takes back the burst the pause ended, not the one before it"
    );
}

#[test]
fn a_pause_ends_the_burst_the_person_is_typing_in_the_frame_harness() {
    a_pause_ends_the_burst_the_person_is_typing(Session::notes());
}

/// Turning to another field ends the burst: the title is a step, the body another, and neither is
/// split into its letters.
fn title_then_body_is_two_steps(mut session: Session) {
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    session.window.type_text("Groceries");
    session.settle();
    let body = session.body();
    session.window.click_at(body.0, body.1);
    session.settle();
    let steps_typed = steps(&session);
    assert_eq!(
        steps_typed.last().copied(),
        Some(9),
        "the title is one step: {steps_typed:?}"
    );
    let steps_before = steps_typed.len();
    session.window.type_text("milk");
    session.settle();
    assert_eq!(
        steps(&session).len(),
        steps_before + 1,
        "the body's burst is a step of its own"
    );
    click_title(&mut session);
    assert_eq!(
        open_note(&mut session),
        ("Groceries".to_owned(), "milk".to_owned()),
        "both fields hold what was typed into them"
    );
}

#[test]
fn typing_the_title_and_then_the_body_is_two_steps() {
    title_then_body_is_two_steps(Session::notes());
}

/// The key of the calculator's expression: the view's own state, bound to a field with no
/// resource behind it, so it is found by what it binds rather than by the field it edits.
fn expression_key(session: &mut Session) -> String {
    let view = session.hosted().view().expect("the window is connected");
    let root = view.root_tree().expect("the window's view");
    find(&root, &|node| {
        node.kind.ends_with("TextInput")
            && node
                .binding
                .as_ref()
                .is_some_and(|binding| binding.field().is_none())
    })
    .expect("the calculator's expression field")
    .key
    .clone()
}

/// A string typed in one burst into the calculator's expression reaches the app whole, and the
/// field the person sees reads it back as typed: the field is bound to the window's own state,
/// whose write-back is the state's rather than a record's, and every character typed is kept in
/// it in the order typed.
fn a_burst_into_the_expression(mut session: Session) {
    let field = session.named("Type a calculation");
    session.window.click_at(field.0, field.1);
    session.settle();
    session.window.type_text("12*(4+3)");
    session.settle();
    let key = expression_key(&mut session);
    let value = session
        .hosted()
        .view()
        .expect("the window is connected")
        .bound_value(&key);
    assert_eq!(
        value,
        Some(tilo_app_window::Value::Text("12*(4+3)".to_owned())),
        "every character typed in the burst is in the field, in order"
    );
    let shown: Vec<String> = session
        .window
        .a11y()
        .into_iter()
        .filter_map(|(_, node)| node.value().map(str::to_owned))
        .collect();
    assert!(
        shown.iter().any(|value| value == "12*(4+3)"),
        "the field the person sees reads the whole burst: {shown:?}"
    );
}

#[test]
fn a_burst_into_the_calculators_expression_reaches_the_app_whole() {
    a_burst_into_the_expression(Session::new(CALCULATOR, "ada"));
}

#[test]
fn a_burst_into_the_calculators_expression_reaches_the_app_whole_in_the_live_window() {
    a_burst_into_the_expression(Session::open(CALCULATOR, "ada", Window::live));
}

/// The titles of the tasks the workspace keeps, as its store holds them.
fn task_titles(session: &mut Session) -> Vec<String> {
    use tilolang_tilo::runtime::Value;
    session.settle();
    let host = session.instance_host();
    let root = host.root_of(TASKS).expect("the tasks root");
    let Ok(Value::List(items)) = host.runtime().read(&root, "items") else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            Value::Ref(item) => match host.runtime().read(&item.target, "title") {
                Ok(Value::Text(title)) => Some(title),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// A click into a task's "Add a subtask" field takes the words typed straight after it, and the
/// words make the step: the field begins one with the whole burst, as a person's one act, rather
/// than the keys reaching only the box on screen.
#[test]
fn a_subtask_typed_after_its_field_is_clicked_is_one_task_with_the_whole_words() {
    let mut session = live_task("Call the landlord");
    assert_eq!(
        task_titles(&mut session),
        ["Call the landlord"],
        "the task the entry made"
    );
    let task = session.named("Call the landlord");
    session.window.click_at(task.0, task.1);
    session.settle();
    let field = session.named("Add a subtask");
    // The person clicks the field and types at once, before the window drew a frame between.
    session.window.click_at(field.0, field.1);
    session.window.type_text("Find the number");
    session.settle();
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    let titles = task_titles(&mut session);
    assert!(
        titles.iter().any(|title| title == "Find the number"),
        "the words typed make the step: {titles:?}"
    );
}

/// A click that puts the keyboard in a field takes the first keys typed straight after it, with no
/// frame between: a person who clicks an empty note's title and types at once keeps every letter.
#[test]
fn a_click_in_a_field_takes_the_first_keys_typed_straight_after_it() {
    let mut session = Session::live_notes();
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    // The keyboard leaves the new note's title for its body: the title is empty and elsewhere.
    let body = session.body();
    session.window.click_at(body.0, body.1);
    session.settle();
    let title = session.field("title");
    session.window.click_at(title.0, title.1);
    // The person types at once, before the window drew a frame between the click and the keys.
    session.window.type_text("Q3");
    session.settle();
    assert_eq!(
        session.field_value("title"),
        Some(tilo_app_window::Value::Text("Q3".to_owned())),
        "the first keys are the field the click focused"
    );
    assert_eq!(
        body_text(&mut session).trim_end(),
        "",
        "and none of them went to the field the keyboard was in"
    );
}

/// `len` characters of plain prose, numbered so a word that went missing or came twice shows: what
/// a person writes, with nothing an editor reads as markup.
fn prose(len: usize) -> String {
    let mut text = String::new();
    let mut word = 0_usize;
    while text.chars().count() < len {
        word = word.saturating_add(1);
        text.push_str("word");
        text.push_str(&word.to_string());
        text.push(' ');
        if word.is_multiple_of(9) {
            text.push_str("And so on. ");
        }
    }
    text.chars().take(len).collect()
}

/// The text the app's own document holds in the field `field` of `of`: what the person typed
/// that reached it, whatever the window shows.
fn stored_text(session: &Session, of: &ResourceRef, field: &str) -> String {
    match session.instance_host().runtime().read(of, field) {
        Ok(Value::Text(text)) => text,
        Ok(Value::Rich(rich)) => rich.written_text(),
        other => panic!("{field} of the document: {other:?}"),
    }
}

/// Words written into a note from elsewhere while the person types fast into it keep both: what
/// the person typed before and after reaches the document whole, beside what the call wrote.
#[test]
fn fast_typing_around_an_edit_from_elsewhere_keeps_both() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::notes();
    new_note_with_title(&mut session, "Shared");
    let first = prose(600);
    session.window.type_text(&first);
    let note = last_note(&session);
    // The note the window shows, as an agent or another device of the person's names it.
    let add_text = session.identity_doing("Note", "add_text");
    let answered = session.invoke_doing(
        &add_text,
        &serde_json::json!({ "text": "Written from elsewhere." }),
    );
    super::assert_succeeded(&answered, "the call wrote into the note");
    let second = " then more words typed straight after it.".repeat(10);
    session.window.type_text(&second);
    session.settle();
    let stored = stored_text(&session, &note, "body");
    let typed = format!("{first}{second}");
    assert!(
        stored.contains(typed.trim_end()),
        "everything the person typed reached the document, in order: {stored:?}"
    );
    assert!(
        stored.contains("Written from elsewhere."),
        "and what the call wrote stays: {stored:?}"
    );
}

/// Another caller, an agent or another device, replaces every `query` in the note the person
/// types in with `with`, through the document's own find: a change of the same paragraph, made
/// before the caret the person left in it.
fn replace_in_note(session: &mut Session, query: &str, with: &str) {
    let identity = session.identity_doing("Note", "find");
    let note = ui::tilo_actions::ActionAddress::parse(&identity)
        .unwrap_or_else(|| panic!("{identity} names a resource and an action"))
        .resource;
    for (action, arguments) in [
        (
            "find",
            serde_json::json!({ "query": query, "window": "w1" }),
        ),
        (
            "replace_all",
            serde_json::json!({ "with": with, "window": "w1" }),
        ),
    ] {
        let address = ui::tilo_actions::ActionAddress::new(note.as_str(), action).encode();
        let answered = session.invoke_doing(&address, &arguments);
        super::assert_succeeded(&answered, &format!("the {action} wrote into the note"));
    }
    session.settle();
}

/// Words another caller writes earlier in the paragraph the person types in keep the person's
/// place: the keys typed after them land right after what they had typed, never over the words
/// written before their caret.
#[test]
fn words_inserted_before_the_caret_keep_the_typing_after_them() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::notes();
    new_note_with_title(&mut session, "Shared");
    session.window.type_text("Alpha beta");
    session.settle();
    let note = last_note(&session);
    assert_eq!(stored_text(&session, &note, "body"), "Alpha beta");
    replace_in_note(&mut session, "Alpha", "Start here Alpha");
    assert_eq!(
        stored_text(&session, &note, "body"),
        "Start here Alpha beta",
        "the call wrote before the caret"
    );
    session.window.type_text(" more");
    session.settle();
    assert_eq!(
        stored_text(&session, &note, "body"),
        "Start here Alpha beta more",
        "the keys typed after it land right after what the person typed"
    );
}

/// Words another caller deletes earlier in the paragraph the person types into keep the person's
/// place: the keys typed after them land right after what they had typed, never past it at the
/// paragraph's end.
#[test]
fn words_deleted_before_the_caret_keep_the_typing_after_them() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::notes();
    new_note_with_title(&mut session, "Shared");
    session.window.type_text("Alpha beta gamma");
    session.settle();
    for _ in 0..5 {
        session
            .window
            .press_key(ui::winit::keyboard::NamedKey::ArrowLeft);
    }
    session.settle();
    let note = last_note(&session);
    replace_in_note(&mut session, "Alpha", "");
    assert_eq!(
        stored_text(&session, &note, "body"),
        " beta gamma",
        "the call deleted words before the caret"
    );
    session.window.type_text("more");
    session.settle();
    assert_eq!(
        stored_text(&session, &note, "body"),
        " beta moregamma",
        "the keys typed after it land right after what the person typed"
    );
}

/// The page of the field box app, as the app's store reads it.
fn fieldbox_page(session: &Session) -> ResourceRef {
    session.instance_host().root_of(FIELDBOX).expect("the page")
}

/// Ten thousand characters typed key by key into a field are whole in the app's document: every
/// key reaches it, though the app takes its frames only every thousand keys and reads none of
/// them between for longer than the connection holds, never only what the window shows.
#[test]
fn ten_thousand_characters_typed_key_by_key_reach_the_apps_document_whole() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(FIELDBOX, "ada", Window::in_harness);
    let page = fieldbox_page(&session);
    let at = session.field("title");
    session.window.click_at(at.0, at.1);
    session.settle();
    let typed = prose(10_000);
    let keys: Vec<char> = typed.chars().collect();
    for burst in keys.chunks(1_000) {
        session.window.type_text(&burst.iter().collect::<String>());
        session.settle();
    }
    assert_eq!(
        session.field_value("title"),
        Some(tilo_app_window::Value::Text(typed.clone())),
        "the window shows every key"
    );
    let stored = stored_text(&session, &page, "title");
    assert_eq!(
        stored.chars().count(),
        typed.chars().count(),
        "every key typed reached the app's document"
    );
    assert_eq!(stored, typed);
}

/// The window's own end of a connection whose other end the test reads: what the app was sent.
fn hosted_of(window: &mut Driver) -> &mut HostedWindow {
    window
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<HostedWindow>())
        .expect("the window is the hosted window")
}

/// The window sends more than the connection holds while its app is busy, then the app reads it
/// all and answers nothing, and the person does nothing more: what waited for room goes anyway.
/// Nothing arriving and no key wakes the window then, so the connection having room again does.
#[test]
fn what_waited_for_room_goes_once_the_app_read_though_it_answers_nothing() {
    use tilo_render_protocol::patch::{ToApp, Transport as _, decode_batch};
    let (ours, theirs) = Channel::pair().expect("the instance's patch connection");
    let mut app = ChannelTransport::new(ours).expect("the app's end");
    let mut window = Driver::new(
        ui::State::new(),
        Box::new(HostedWindow::over(theirs)),
        VIEWPORT,
    );
    window.relayout();
    // Calls the window serves, each one batch to the app: more than the connection holds.
    let call = vec![b'x'; 4_000];
    let mut sent = 0_usize;
    while !hosted_of(&mut window)
        .view()
        .expect("the window is connected")
        .waits_for_room()
    {
        hosted_of(&mut window).serve_call(call.clone(), None);
        sent = sent.saturating_add(1);
        assert!(sent < 100_000, "the connection holds whatever is sent");
    }
    for _ in 0..50 {
        hosted_of(&mut window).serve_call(call.clone(), None);
        sent = sent.saturating_add(1);
    }
    // From here the app reads and sends nothing, and the window draws only a frame it was woken
    // for.
    let mut served = 0_usize;
    let began = std::time::Instant::now();
    loop {
        while let Some(batch) = app.recv().expect("the app reads") {
            let messages: Vec<ToApp> = decode_batch(&batch).expect("a batch");
            served = served.saturating_add(
                messages
                    .iter()
                    .filter(|message| matches!(message, ToApp::Serving { call, .. } if !call.is_empty()))
                    .count(),
            );
        }
        if served == sent {
            break;
        }
        assert!(
            began.elapsed() < std::time::Duration::from_secs(20),
            "the app was handed {served} of the {sent} calls sent, and nothing wakes the window \
             to send the rest"
        );
        if window
            .park_until(tilo_process_services::time::now() + std::time::Duration::from_millis(20))
        {
            window.relayout();
        }
    }
    assert!(
        !hosted_of(&mut window)
            .view()
            .expect("the window is connected")
            .waits_for_room(),
        "nothing waits any more"
    );
}

/// Ten thousand keys typed one by one into a note's rich body cost as much at its end as at its
/// start: each key goes to the app as the change it made, never as the paragraph it changed, so a
/// long note types as quickly as a short one, and an app catching up on what it was sent takes the
/// keys as the one change they make. Every character reaches the app's document, in order.
#[test]
fn ten_thousand_keys_typed_into_a_rich_note_cost_as_much_at_its_end_as_at_its_start() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::notes();
    new_note_with_title(&mut session, "Long");
    let note = last_note(&session);
    // A note as a person writes one: paragraphs of a few sentences each.
    let typed: String = prose(10_000)
        .split_inclusive("And so on. ")
        .enumerate()
        .map(|(sentence, words)| {
            if sentence % 3 == 2 {
                format!("{}\n", words.trim_end())
            } else {
                words.to_owned()
            }
        })
        .collect::<String>()
        .chars()
        .take(10_000)
        .collect();
    let keys: Vec<char> = typed.chars().collect();
    // Each thousand keys: what the window took to take them, and what the app then took to catch
    // up on them.
    let mut costs = Vec::new();
    for burst in keys.chunks(1_000) {
        let began = std::time::Instant::now();
        for key in burst {
            if *key == '\n' {
                session
                    .window
                    .press_key(ui::winit::keyboard::NamedKey::Enter);
            } else {
                session.window.type_text(&key.to_string());
            }
            session.window.frame();
        }
        let typed_in = began.elapsed();
        session.settle();
        costs.push((typed_in, began.elapsed().saturating_sub(typed_in)));
    }
    let total = |(window, app): (std::time::Duration, std::time::Duration)| window + app;
    let (first, last) = (total(costs[0]), total(costs[costs.len() - 1]));
    assert!(
        last < first * 3,
        "the last thousand keys took {last:?} and the first {first:?}: a key costs more the longer \
         the note is (the window's part and the app's of each thousand: {costs:?})"
    );
    // The app takes the thousand keys it was sent as the changes they make: catching up costs
    // what they changed, not a write of the note for every one of them.
    for (thousand, (_, app)) in costs.iter().enumerate() {
        assert!(
            *app < std::time::Duration::from_secs(15),
            "the app took {app:?} to catch up on thousand {thousand} ({costs:?})"
        );
    }
    assert_eq!(
        stored_text(&session, &note, "body").trim_end(),
        typed,
        "every key typed reached the app's document, in order"
    );
}

/// A view that reads a field the person types into a code editor is drawn again with the typing:
/// the title written in the editor puts the badge that says so in the window's tree.
#[test]
fn a_view_that_reads_the_field_the_person_typed_into_a_code_editor_is_drawn_again() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(DIRTYBOX, "ada", Window::in_harness);
    let at = session.field("title");
    session.window.click_at(at.0, at.1);
    session.settle();
    session.window.type_text("hello");
    session.settle();
    let said: Vec<String> = session
        .window
        .a11y()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
        .collect();
    assert!(
        said.iter().any(|label| label == "Changed"),
        "the view that reads the title is drawn again with it: {said:?}"
    );
}

/// A detail page draws again after a splice to the record it shows: typing into the field of the
/// book opened beside the shelf puts the badge that reads the same field in the page.
#[test]
fn a_detail_page_is_drawn_again_after_a_typed_edit() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(DETAILBOX, "ada", Window::in_harness);
    session.window.press_named("Add a book");
    session.settle();
    session.window.press_named("Untitled");
    session.settle();
    let at = session.field("title");
    session.window.click_at(at.0, at.1);
    session.settle();
    session.window.type_text("hello");
    session.settle();
    let said: Vec<String> = session
        .window
        .a11y()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
        .collect();
    assert!(
        said.iter().any(|label| label == "Changed"),
        "the detail page reads the title it edits: {said:?}"
    );
}

/// A template view given view state is drawn again with the typing: the badge its head reads
/// from the title appears once the field below it holds a title.
#[test]
fn a_template_view_given_state_is_drawn_again_with_typing() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(STATEBOX, "ada", Window::in_harness);
    let at = session.field("title");
    session.window.click_at(at.0, at.1);
    session.settle();
    session.window.type_text("hello");
    session.settle();
    let said: Vec<String> = session
        .window
        .a11y()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
        .collect();
    assert!(
        said.iter().any(|label| label == "Changed"),
        "the template's head reads the title it edits: {said:?}"
    );
}

/// Three tasks typed into the entry one after another, each put down with Enter, as a person
/// writes a list: all three are made, the last as surely as the first. Also on a loaded device,
/// whose store holds back what the window's views read: every key of all three waits behind the
/// answers, in order, and none is let go.
#[test]
fn three_tasks_typed_one_after_another_are_all_made() {
    let slow = tilolang_process::testing::Slow::for_passes(3);
    for (settle_between, over_slow_store) in [(false, false), (true, false), (false, true)] {
        let mut session = if over_slow_store {
            Session::over_slow_store(TASKS, &slow, Window::live)
        } else {
            Session::live_tasks()
        };
        choose(&mut session, "New task");
        for (at, title) in ["Buy milk", "Call the landlord", "Ship the release"]
            .into_iter()
            .enumerate()
        {
            if at > 0 {
                session.window.chord(&["ctrl"], "a");
            }
            session.window.type_text(title);
            session
                .window
                .press_key(ui::winit::keyboard::NamedKey::Enter);
            if settle_between {
                session.settle();
            }
        }
        let typed = ["Buy milk", "Call the landlord", "Ship the release"];
        let titles = task_titles(&mut session);
        let made: Vec<&str> = titles
            .iter()
            .map(String::as_str)
            .filter(|title| typed.contains(title))
            .collect();
        assert_eq!(
            made, typed,
            "each task was made once, in the order it was typed (settled between: \
             {settle_between}, over a slow store: {over_slow_store}): {titles:?}"
        );
    }
}

/// The notebook's notes, oldest first, as the store lists them.
fn notes_of(session: &Session) -> Vec<ResourceRef> {
    let host = session.instance_host();
    let notebook = host.root_of(NOTES).expect("the notebook");
    let Ok(Value::List(items)) = host.runtime().read(&notebook, "notes") else {
        panic!("the notebook lists its notes");
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            Value::Ref(note) => Some(std::rc::Rc::unwrap_or_clone(note.target)),
            _ => None,
        })
        .collect()
}

/// A person presses New note and, before the app has answered, clicks the title of the note the
/// page still shows and types a word: they titled the note in front of them. The press finishing
/// halfway through the word takes none of it, and the page stays on the note they type in.
#[test]
fn a_title_clicked_while_new_note_runs_takes_the_whole_word() {
    a_title_clicked_while_new_note_runs(Session::notes());
}

/// [`a_title_clicked_while_new_note_runs_takes_the_whole_word`], over a store slow to answer what
/// the window's views read: the tree waits on it as the press lands.
#[test]
fn a_title_clicked_while_new_note_runs_over_a_slow_store_takes_the_whole_word() {
    let slow = tilolang_process::testing::Slow::for_passes(3);
    a_title_clicked_while_new_note_runs(Session::notes_over_slow_store(&slow));
}

fn a_title_clicked_while_new_note_runs(mut session: Session) {
    let _settled = ui::motion::testing::settled();
    press_new_note(&mut session);
    session.settle();
    let shown = last_note(&session);
    press_new_note(&mut session);
    let title = session.field("title");
    session.window.click_at(title.0, title.1);
    session.window.type_text("T");
    // The app runs the press and answers before the window draws again: the rest of the word is
    // typed after the answer.
    session.settle_host();
    session.window.type_text("rip to Lisbon");
    session.settle();
    let notes = notes_of(&session);
    assert_eq!(notes.len(), 2, "the press made its note: {notes:?}");
    let made = notes
        .iter()
        .find(|note| **note != shown)
        .expect("the note the press made")
        .clone();
    assert_eq!(
        stored_text(&session, &shown, "title"),
        "Trip to Lisbon",
        "the note the person clicked has every letter they typed"
    );
    assert_eq!(
        stored_text(&session, &made, "title"),
        "",
        "the note the press made has none of them"
    );
    assert_eq!(
        session.field_value("title"),
        Some(tilo_app_window::Value::Text("Trip to Lisbon".to_owned())),
        "the page still shows the note the person types in"
    );
    let mut titles = session.titles();
    titles.sort();
    assert_eq!(
        titles,
        ["Trip to Lisbon", "Untitled"],
        "the tree names each note as it is titled"
    );
}

/// A person presses New note, clicks the title of the note the page still shows, and writes its
/// title and on into its body while the press runs, the app answering halfway through the body:
/// title and body are the clicked note's, and the note the press made holds none of it.
#[test]
fn a_title_and_body_written_while_new_note_runs_stay_with_the_clicked_note() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::notes();
    press_new_note(&mut session);
    session.settle();
    let shown = last_note(&session);
    press_new_note(&mut session);
    let title = session.field("title");
    session.window.click_at(title.0, title.1);
    session.window.type_text("Trip to Lisbon");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.window.type_text("Pack");
    session.settle_host();
    session.window.type_text("ing");
    session.settle();
    let notes = notes_of(&session);
    let made = notes
        .iter()
        .find(|note| **note != shown)
        .expect("the note the press made")
        .clone();
    assert_eq!(stored_text(&session, &shown, "title"), "Trip to Lisbon");
    assert_eq!(
        stored_text(&session, &shown, "body").trim_end(),
        "Packing",
        "the body written under the title is the clicked note's"
    );
    assert_eq!(
        (
            stored_text(&session, &made, "title"),
            stored_text(&session, &made, "body").trim_end().to_owned()
        ),
        (String::new(), String::new()),
        "the note the press made holds none of it"
    );
}
