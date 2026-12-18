//! A note's history in the Notes window as a person uses it: the note's page draws none of its
//! own, and the window bar's History shows the system's (`std.history`) of the note the window
//! shows — who changed it and when, an agent's run as one entry that opens to each change; each
//! moment reads as how long ago it was, the window sleeping until that reads differently and
//! showing it anew when it does; and a second press shows the note again.
//!
//! With `TILO_HISTORY_SHOTS=<dir>` the test writes the note's window, light and dark, with the
//! run's entry closed and open.

use super::Session;
use serde_json::Map;
use tilo_process_services::time::testing::with_wall;

use crate::change_marks::{Driven as _, action_id, named, published_with, run, settle};
use crate::history_window::{after, press_history, shoot, shows_history, sleeps_for, times};

const NOTES: &str = "so.tilo.notes";
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one flow end to end: a note's changes, its history, and the moments it reads anew"
)]
fn a_notes_history_shows_who_changed_it_and_when_and_reads_anew_as_time_passes() {
    let _settled = ui::motion::testing::settled();
    let mut app = Session::notes();
    let root = super::root_id(&app, NOTES);
    let notebook = format!("tl:{NOTES}:{root}");
    let new_note = action_id(&mut app, &notebook, "New note");
    // The whole setup runs at one wall clock: what the test measures is how long ago the moment
    // reads, and the machine's own speed under load is no part of that.
    let made = tilo_process_services::time::SystemTime::now();
    with_wall(made, || {
        app.invoke(None, None, &notebook, &new_note, &Map::new())
            .unwrap();
        settle(&mut app);
        let note = published_with(&mut app, &notebook, "Rename…");
        let retitle = action_id(&mut app, &note, "Rename…");
        let titled = |title: &str| {
            let mut args = Map::new();
            args.insert("title".to_owned(), title.into());
            args
        };
        app.invoke(None, None, &note, &retitle, &titled("Groceries"))
            .unwrap();
        // An agent's run renames it three times: one entry of three changes.
        let (agent, ambient) = run();
        for title in ["Shopping", "Shopping list", "Weekly shop"] {
            app.invoke(
                Some(agent.clone()),
                Some(&ambient),
                &note,
                &retitle,
                &titled(title),
            )
            .unwrap();
        }
        settle(&mut app);
    });

    // Opened, a moment after: the note's page holds no history; the window's bar offers it, and
    // its History shows the note's, newest first, each entry saying when.
    let soon = after(made, 1);
    let shown = with_wall(soon, || {
        let row = named(&mut app, "ListRow", "Weekly shop");
        app.harness()
            .click_at(row[0] + row[2] / 4.0, row[1] + row[3] / 2.0);
        settle(&mut app);
        assert!(
            !shows_history(&mut app),
            "the note's page draws no history of its own"
        );
        assert_eq!(
            app.harness().window_history_control(),
            Some(ui::history_api::HistoryControl::Closed),
            "the window offers its bar's History"
        );
        assert!(press_history(&mut app), "the window's History stands open");
        assert!(
            shows_history(&mut app),
            "the window shows the note's history"
        );
        times(&mut app)
    });
    // Ada's making and the title she typed after it are acts of their own, and the run's three
    // renames are one entry: three steps.
    assert_eq!(shown.len(), 3, "the run's entry and Ada's two: {shown:?}");
    // The window sleeps until a moment it shows reads differently: under a minute and a half
    // after it was made (the first count a just-made moment moves to), and not at once.
    let sleeps = with_wall(soon, || sleeps_for(&mut app)).expect("the window waits to read anew");
    let made_ago = soon.duration_since(made).unwrap();
    // The wake lands on the whole second the text moves to, which stands up to a second past
    // the bucket this reads from, and the frame's own scheduling a moment past that: the grain
    // is the clock's, not the moment's.
    let bucket = tilo_process_services::time::Duration::from_secs(90)
        .saturating_sub(made_ago)
        .saturating_add(tilo_process_services::time::Duration::from_secs(2));
    assert!(
        sleeps > tilo_process_services::time::Duration::ZERO && sleeps <= bucket,
        "the window wakes when the moment's text next changes: {sleeps:?} within {bucket:?} (made {made_ago:?} ago)"
    );
    with_wall(soon, || {
        shoot(&mut app, "notes-history", settle);
        let show = named(&mut app, "Button", "Show changes");
        app.harness()
            .click_at(show[0] + show[2] / 2.0, show[1] + show[3] / 2.0);
        settle(&mut app);
        // The run's entry, the three acts it opened to, and Ada's making and title: six
        // moments, each saying its own.
        assert_eq!(
            times(&mut app).len(),
            6,
            "opened, the run's entry shows each change's moment"
        );
        shoot(&mut app, "notes-history-open", settle);
    });

    // Three minutes on, the deadline is due: the frame it wakes for shows each moment anew.
    let later = after(made, 180);
    let anew = with_wall(later, || {
        let due = app
            .harness()
            .frame_schedule()
            .next_wake_deadline
            .is_some_and(|deadline| deadline <= tilo_process_services::time::now());
        assert!(
            due,
            "the window's deadline is due once the text reads differently"
        );
        settle(&mut app);
        times(&mut app)
    });
    assert!(
        anew.iter().all(|now| !shown.contains(now)),
        "every moment reads anew: {shown:?} then {anew:?}"
    );

    // Pressed again, the window shows the note again.
    assert!(
        !press_history(&mut app),
        "the window's History stands closed"
    );
    assert!(!shows_history(&mut app), "the history went");
    crate::change_marks::text_field(&mut app, "Weekly shop");
}

/// The rects of the nodes of `widget` whose name starts with `name`, top to bottom as the
/// window draws them.
fn rects_named(
    app: &mut impl crate::change_marks::Driven,
    widget: &str,
    name: &str,
) -> Vec<[f64; 4]> {
    let snapshot = app.harness().inspection();
    snapshot
        .root
        .nodes()
        .into_iter()
        .filter(|node| {
            node.widget == widget
                && node
                    .semantics
                    .as_ref()
                    .and_then(|semantics| semantics.name.as_deref())
                    .is_some_and(|named| named.starts_with(name))
        })
        .map(|node| node.rect)
        .collect()
}

/// Write the window as `<name>-light.png` and `<name>-dark.png` under the build's own scratch,
/// where a run keeps its shots: a build tree is read-only, and the output is fetched from here.
fn shoot_here<W: crate::change_marks::Driven>(app: &mut W, name: &str, settle: impl Fn(&mut W)) {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("p2a-shots");
    std::fs::create_dir_all(&dir).expect("the shots' directory is written");
    for (shade, theme) in [("light", ui::Theme::light()), ("dark", ui::Theme::dark())] {
        app.harness().set_theme(theme);
        settle(app);
        app.harness()
            .render_png(&dir.join(format!("{name}-{shade}.png")));
    }
    app.harness().set_theme(ui::Theme::light());
    settle(app);
}

/// Where the window draws the node of `role` whose label starts with `name`, from its
/// accessible tree: a menu's items draw over the page, not among the page's nodes.
fn rect_of_role(
    app: &mut impl crate::change_marks::Driven,
    role: ui::accesskit::Role,
    name: &str,
) -> [f64; 4] {
    let nodes = app.harness().a11y_nodes();
    let bounds = nodes.iter().find_map(|(_, node)| {
        (node.role() == role
            && node
                .label()
                .map(str::trim)
                .is_some_and(|label| label.starts_with(name)))
        .then(|| node.bounds())
        .flatten()
    });
    let rect = bounds.unwrap_or_else(|| {
        let shown: Vec<_> = nodes
            .iter()
            .filter(|(_, node)| node.role() == role)
            .map(|(_, node)| node.label().map(str::to_owned))
            .collect();
        panic!("no {role:?} starts with {name}: {shown:?}")
    });
    [rect.x0, rect.y0, rect.x1 - rect.x0, rect.y1 - rect.y0]
}

/// Where the text field whose placeholder is `placeholder` is drawn, from the window's
/// accessible tree: a field's placeholder is where the person reads what it takes.
fn field_with_placeholder(
    app: &mut impl crate::change_marks::Driven,
    placeholder: &str,
) -> [f64; 4] {
    let nodes = app.harness().a11y_nodes();
    // The field is named by the words it shows while it is empty: a field given no name of its
    // own is its hint's, so a reader and this test find it by either.
    let bounds = nodes.iter().find_map(|(_, node)| {
        (node.placeholder().map(str::trim) == Some(placeholder)
            || node.label().map(str::trim) == Some(placeholder))
        .then(|| node.bounds())
        .flatten()
    });
    let rect = bounds.unwrap_or_else(|| panic!("no field takes {placeholder}"));
    [rect.x0, rect.y0, rect.x1 - rect.x0, rect.y1 - rect.y0]
}

/// Press the middle of the rect `rect`.
fn press_rect(app: &mut impl crate::change_marks::Driven, rect: [f64; 4]) {
    app.harness()
        .click_at(rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    app.settle();
}

/// A note goes back to the version a person picked through the review the window shows first:
/// the restore is offered on every step, the dialog names what it changes, and confirming it
/// takes the note back to how it was made.
#[test]
fn a_notes_history_restores_a_version_through_a_review() {
    let _settled = ui::motion::testing::settled();
    let mut app = Session::notes();
    let root = super::root_id(&app, NOTES);
    let notebook = format!("tl:{NOTES}:{root}");
    let new_note = action_id(&mut app, &notebook, "New note");
    app.invoke(None, None, &notebook, &new_note, &Map::new())
        .unwrap();
    settle(&mut app);
    let note = published_with(&mut app, &notebook, "Rename…");
    let retitle = action_id(&mut app, &note, "Rename…");
    // An agent's run names it, a step of its own beside the one that made it, so the making
    // stands as an older version the window can go back to.
    let (agent, ambient) = run();
    for title in ["Groceries", "Shopping"] {
        let mut args = Map::new();
        args.insert("title".to_owned(), title.into());
        app.invoke(Some(agent.clone()), Some(&ambient), &note, &retitle, &args)
            .unwrap();
    }
    settle(&mut app);

    // The note's page, then its history.
    let row = named(&mut app, "ListRow", "Shopping");
    app.harness()
        .click_at(row[0] + row[2] / 4.0, row[1] + row[3] / 2.0);
    settle(&mut app);
    assert!(press_history(&mut app), "the window's History stands open");

    // The step that made the note is the oldest, drawn furthest down: its menu offers going
    // back to it.
    let menus = rects_named(&mut app, "MenuButton", "Actions for this change");
    let oldest = menus
        .iter()
        .max_by(|one, other| one[1].total_cmp(&other[1]))
        .copied()
        .expect("a step offers its menu");
    press_rect(&mut app, oldest);
    let restore = rect_of_role(
        &mut app,
        ui::accesskit::Role::MenuItem,
        "Restore this version",
    );
    press_rect(&mut app, restore);

    // The review reads what the restore would change before it changes anything.
    let confirm = rect_of_role(&mut app, ui::accesskit::Role::Button, "Restore version");
    let _refresh = rect_of_role(&mut app, ui::accesskit::Role::Button, "Refresh review");
    press_rect(&mut app, confirm);
    // The note goes back to how it was made: its title is the one the making left, empty.
    let host = app.instance_host();
    let path = note
        .strip_prefix(&format!("tl:{NOTES}:"))
        .expect("the note is published by its app");
    let ty = host.store().type_of_id(path).expect("the note's type");
    let at = tilolang_tilo::runtime::ResourceRef::parse_id(path, ty).expect("the note's id");
    let title = host.runtime().read(&at, "title").expect("the note reads");
    assert_eq!(
        title.as_text(),
        Some(""),
        "the restore took the note back to how it was made"
    );
    // The newest step reads as the restore it is, said by the person who restored it, never as
    // the rename the change made.
    settle(&mut app);
    let newest = times(&mut app);
    let first = newest.first().cloned().unwrap_or_default();
    assert!(first.starts_with("You restored it"), "{newest:?}");
}

/// A note's history lets a person name the version the note stands at: the name field stands
/// over the steps, saving it names that version, and the step that holds it says so.
#[test]
fn a_notes_history_names_the_version_it_stands_at() {
    let _settled = ui::motion::testing::settled();
    let mut app = Session::notes();
    let root = super::root_id(&app, NOTES);
    let notebook = format!("tl:{NOTES}:{root}");
    let new_note = action_id(&mut app, &notebook, "New note");
    app.invoke(None, None, &notebook, &new_note, &Map::new())
        .unwrap();
    settle(&mut app);
    let note = published_with(&mut app, &notebook, "Rename…");
    let retitle = action_id(&mut app, &note, "Rename…");
    let mut args = Map::new();
    args.insert("title".to_owned(), "Groceries".into());
    app.invoke(None, None, &note, &retitle, &args).unwrap();
    settle(&mut app);

    let row = named(&mut app, "ListRow", "Groceries");
    app.harness()
        .click_at(row[0] + row[2] / 4.0, row[1] + row[3] / 2.0);
    settle(&mut app);
    assert!(press_history(&mut app), "the window's History stands open");

    // The name field stands over the steps: typing a name and saving it names the version the
    // note stands at.
    let field = field_with_placeholder(&mut app, "Version name");
    press_rect(&mut app, field);
    app.harness().type_text("Before the shop");
    settle(&mut app);
    let save = rects_named(&mut app, "Button", "Save name");
    assert_eq!(save.len(), 1, "the field offers saving the name");
    press_rect(&mut app, save[0]);

    // The step that holds the version says its name, and the field stands empty again.
    named(&mut app, "Text", "Named “Before the shop”");
}

/// A note's history compares the version a person picks with how the note stands now: the
/// newest version compared with now has nothing after it, and the comparison closes again.
#[test]
fn a_notes_history_compares_a_version_with_now() {
    let _settled = ui::motion::testing::settled();
    let mut app = Session::notes();
    let root = super::root_id(&app, NOTES);
    let notebook = format!("tl:{NOTES}:{root}");
    let new_note = action_id(&mut app, &notebook, "New note");
    app.invoke(None, None, &notebook, &new_note, &Map::new())
        .unwrap();
    settle(&mut app);
    let note = published_with(&mut app, &notebook, "Rename…");
    let retitle = action_id(&mut app, &note, "Rename…");
    let mut args = Map::new();
    args.insert("title".to_owned(), "Groceries".into());
    app.invoke(None, None, &note, &retitle, &args).unwrap();
    settle(&mut app);

    let row = named(&mut app, "ListRow", "Groceries");
    app.harness()
        .click_at(row[0] + row[2] / 4.0, row[1] + row[3] / 2.0);
    settle(&mut app);
    assert!(press_history(&mut app), "the window's History stands open");

    // The newest step compared with now: nothing stands after it.
    let menus = rects_named(&mut app, "MenuButton", "Actions for this change");
    let newest = menus
        .iter()
        .min_by(|one, other| one[1].total_cmp(&other[1]))
        .copied()
        .expect("a step offers its menu");
    press_rect(&mut app, newest);
    let compare = rect_of_role(&mut app, ui::accesskit::Role::MenuItem, "Compare with now");
    press_rect(&mut app, compare);
    named(&mut app, "Text", "Nothing changed since then");

    // Closed, the comparison goes.
    let hide = rects_named(&mut app, "Button", "Hide comparison");
    assert_eq!(hide.len(), 1, "the comparison offers closing it");
    press_rect(&mut app, hide[0]);
    assert!(
        rects_named(&mut app, "Text", "Nothing changed since then").is_empty(),
        "the comparison went"
    );
}

/// The review dialog and the named versions as a person sees them, at a phone's column and a
/// window's: the test walks both flows and writes what the window draws under the worktree's
/// scratch, light and dark.
#[test]
fn a_notes_history_shows_its_review_and_its_names() {
    let _settled = ui::motion::testing::settled();
    let mut app = Session::notes();
    let root = super::root_id(&app, NOTES);
    let notebook = format!("tl:{NOTES}:{root}");
    let new_note = action_id(&mut app, &notebook, "New note");
    app.invoke(None, None, &notebook, &new_note, &Map::new())
        .unwrap();
    settle(&mut app);
    let note = published_with(&mut app, &notebook, "Rename…");
    let retitle = action_id(&mut app, &note, "Rename…");
    let mut args = Map::new();
    args.insert("title".to_owned(), "Groceries".into());
    app.invoke(None, None, &note, &retitle, &args).unwrap();
    // An agent's run names it again, a step of its own: the making stands as an older version
    // the review can go back to, and what it changes is shown.
    let (agent, ambient) = run();
    let mut args = Map::new();
    args.insert("title".to_owned(), "Shopping".into());
    app.invoke(Some(agent), Some(&ambient), &note, &retitle, &args)
        .unwrap();
    settle(&mut app);
    let row = named(&mut app, "ListRow", "Shopping");
    app.harness()
        .click_at(row[0] + row[2] / 4.0, row[1] + row[3] / 2.0);
    settle(&mut app);

    assert!(press_history(&mut app), "the window's History stands open");
    // One version named, read at both sizes.
    let field = field_with_placeholder(&mut app, "Version name");
    press_rect(&mut app, field);
    app.harness().type_text("Before the shop");
    settle(&mut app);
    let save = rects_named(&mut app, "Button", "Save name");
    assert_eq!(save.len(), 1, "the field offers saving the name");
    press_rect(&mut app, save[0]);

    for (tag, viewport) in [("390", (390, 780)), ("1280", (1280, 800))] {
        app.harness()
            .resize(viewport)
            .expect("the window takes the size");
        settle(&mut app);
        shoot_here(&mut app, &format!("history-named-{tag}"), settle);
        // The version a person picked, as the review reads it before anything changes.
        let menus = rects_named(&mut app, "MenuButton", "Actions for this change");
        let oldest = menus
            .iter()
            .max_by(|one, other| one[1].total_cmp(&other[1]))
            .copied()
            .expect("a step offers its menu");
        press_rect(&mut app, oldest);
        let restore = rect_of_role(
            &mut app,
            ui::accesskit::Role::MenuItem,
            "Restore this version",
        );
        press_rect(&mut app, restore);
        shoot_here(&mut app, &format!("history-review-{tag}"), settle);
        let cancel = rect_of_role(&mut app, ui::accesskit::Role::Button, "Cancel");
        press_rect(&mut app, cancel);
    }
}
