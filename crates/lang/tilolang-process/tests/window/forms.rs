//! An action waiting for its arguments opens its form (forms-and-diagrams.md §1), in Tasks as a
//! person uses it: a task's menu holds the day's commands under "Plan", "Pick date…" among them,
//! whose parameters nobody gave; choosing one shows its form over the window, a day that does not
//! read keeps the submit disabled, what was typed survives closing the form, and submit runs the
//! action once.
//!
//! With `TILO_FORMS_SHOTS=<dir>` the test `shots` writes the open form at desktop and phone
//! sizes, light and dark.

use crate::change_marks::TestApp;
use crate::change_marks::{at_rest as settle, right_click};
use tilolang_process::window::app::TlApp;

const DESKTOP: (u32, u32) = (1280, 800);
const PHONE: (u32, u32) = (420, 860);

fn staged(viewport: (u32, u32)) -> TestApp<TlApp> {
    let mut app = crate::change_marks::staged("tasks", "a busy week", viewport);
    // The scenario answers with a task, shown open where it stands. Choosing a place leaves it,
    // as a person does, so what the test reads next is the list.
    open_place(&mut app, "Inbox");
    app
}

/// Chooses the sidebar's place `label`, as a person does: what is due before today waits in
/// Today, and the inbox holds only what no day and no project sorts.
fn open_place(app: &mut TestApp<TlApp>, label: &str) {
    let bounds = accessible(app)
        .into_iter()
        .find(|node| {
            node.role == ui::a11y::Role::TreeItem
                && node
                    .name
                    .as_deref()
                    .is_some_and(|name| name.starts_with(label))
        })
        .and_then(|node| node.bounds)
        .unwrap_or_else(|| panic!("the sidebar offers {label}: {:?}", all_names(app)));
    app.harness().click_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    settle(app);
}

/// Every accessible node of the window.
fn accessible(app: &mut TestApp<TlApp>) -> Vec<ui::a11y::AccessNode> {
    let snapshot = app.harness().inspection();
    (snapshot.root.nodes().into_iter())
        .filter_map(|node| node.semantics.as_ref())
        .flat_map(ui::a11y::AccessNode::nodes)
        .cloned()
        .collect()
}

/// Where the accessible node named `name` (of `role`, when given) is drawn.
fn bounds_of(
    app: &mut TestApp<TlApp>,
    name: &str,
    role: Option<ui::a11y::Role>,
) -> Option<ui::kurbo::Rect> {
    accessible(app)
        .into_iter()
        .rev()
        .filter(|node| node.name.as_deref() == Some(name))
        .filter(|node| role.is_none_or(|role| node.role == role))
        .find_map(|node| node.bounds)
        .map(|b| ui::kurbo::Rect::new(b.x0, b.y0, b.x1, b.y1))
}

/// Every accessible name in the window, for a failure's message.
fn all_names(app: &mut TestApp<TlApp>) -> Vec<String> {
    accessible(app)
        .into_iter()
        .filter_map(|node| node.name)
        .collect()
}

/// Whether some node in the window says `text`.
fn reads(app: &mut TestApp<TlApp>, text: &str) -> bool {
    accessible(app).iter().any(|node| {
        node.name.as_deref().is_some_and(|name| name.contains(text))
            || node
                .value
                .as_deref()
                .is_some_and(|value| value.contains(text))
    })
}

/// The open menu's items, in order.
fn menu_items(app: &mut TestApp<TlApp>) -> Vec<String> {
    accessible(app)
        .into_iter()
        .filter(|node| node.role == ui::a11y::Role::MenuItem)
        .filter_map(|node| node.name)
        .collect()
}

/// The form's submit button, by its label: whether it can be pressed.
fn submit(app: &mut TestApp<TlApp>, label: &str) -> Option<((), bool)> {
    accessible(app)
        .into_iter()
        .rev()
        .find(|node| node.role == ui::a11y::Role::Button && node.name.as_deref() == Some(label))
        .map(|node| ((), !node.state.disabled))
}

/// Close the form the way a person does from the keyboard: Escape is its Cancel.
fn escape(app: &mut TestApp<TlApp>) {
    app.harness().key("Escape");
    settle(app);
}

fn click(app: &mut TestApp<TlApp>, at: ui::kurbo::Point) {
    app.harness().click_at(at.x, at.y);
    settle(app);
}

/// The row of the task `title` in the list: a task opened in the window's content column titles
/// its page with the same name, and the person's menu is the row's.
fn task_row(app: &mut TestApp<TlApp>, title: &str) -> ui::kurbo::Rect {
    bounds_of(app, title, Some(ui::a11y::Role::ListItem))
        .unwrap_or_else(|| panic!("the task {title} shows: {:?}", all_names(app)))
}

/// Open the menu of the task `title` and choose `item`.
fn choose(app: &mut TestApp<TlApp>, title: &str, item: &str) {
    choose_in(app, title, None, item);
}

/// Open the menu of the task `title`, the run `run` of it when one is named, and choose `item`:
/// a command the view puts in a run stands under that run's row.
fn choose_in(app: &mut TestApp<TlApp>, title: &str, run: Option<&str>, item: &str) {
    let row = task_row(app, title);
    right_click(app, (row.center().x, row.center().y));
    if let Some(run) = run {
        let items = menu_items(app);
        let at = bounds_of(app, run, Some(ui::a11y::Role::MenuItem))
            .unwrap_or_else(|| panic!("the menu offers the {run} run: {items:?}"));
        click(app, at.center());
    }
    let items = menu_items(app);
    let at = bounds_of(app, item, Some(ui::a11y::Role::MenuItem))
        .unwrap_or_else(|| panic!("the menu offers {item}: {items:?}"));
    click(app, at.center());
}

/// Opens the run `run` of the task `title`'s menu, as a person opens a group of commands, and
/// answers the commands it holds.
fn open_run(app: &mut TestApp<TlApp>, title: &str, run: &str) -> Vec<String> {
    choose_open(app, title, run);
    menu_items(app)
}

/// Opens the menu of the task `title` and the run `run` of it, without choosing a command.
fn choose_open(app: &mut TestApp<TlApp>, title: &str, run: &str) {
    let row = task_row(app, title);
    right_click(app, (row.center().x, row.center().y));
    let items = menu_items(app);
    let at = bounds_of(app, run, Some(ui::a11y::Role::MenuItem))
        .unwrap_or_else(|| panic!("the menu offers the {run} run: {items:?}"));
    click(app, at.center());
}

/// The form's field named `label`, which has the keyboard: a form opens on its first field.
fn field(app: &mut TestApp<TlApp>, label: &str) {
    let focused = accessible(app).into_iter().any(|node| {
        node.role == ui::a11y::Role::TextInput
            && node.name.as_deref() == Some(label)
            && node.state.focused
    });
    assert!(
        focused,
        "the form has its field {label}, focused: {:?}",
        all_names(app)
    );
}

#[test]
fn a_tasks_menu_offers_the_actions_that_ask_for_more() {
    let _settled = ui::motion::testing::settled();
    let mut app = staged(DESKTOP);
    open_place(&mut app, "Today");
    // The commands the view gives a run of their own fold into the run's row: the day's asks
    // until when, so the run opens to commands that say so. The assignment's questions all have
    // a default, so it stands plainly on its own.
    let items = open_run(&mut app, "Book a haircut", "Plan");
    for run in ["Plan", "More"] {
        assert!(items.iter().any(|shown| shown == run), "{run}: {items:?}");
    }
    assert!(items.iter().any(|shown| shown == "Assign"), "{items:?}");
    for item in ["Pick date…", "Set time…", "Remind me…"] {
        assert!(
            items.iter().any(|shown| shown == item),
            "{item} in the Plan run: {items:?}"
        );
    }
}

#[test]
fn picking_a_day_asks_until_when_and_runs_once_the_day_reads() {
    let _settled = ui::motion::testing::settled();
    let mut app = staged(DESKTOP);
    open_place(&mut app, "Today");
    choose_in(&mut app, "Book a haircut", Some("Plan"), "Pick date…");
    assert!(
        reads(&mut app, "Pick date…"),
        "the form is titled by its action: {:?}",
        all_names(&mut app)
    );
    let Some(((), enabled)) = submit(&mut app, "Pick date") else {
        let nodes: Vec<String> = accessible(&mut app)
            .into_iter()
            .map(|node| format!("{:?} {:?} {:?}", node.role, node.name, node.state.disabled))
            .collect();
        panic!("the form has its submit: {nodes:#?}");
    };
    // A day may be none, which clears the task's: an empty form submits, and only a day that
    // does not read waits.
    assert!(
        enabled,
        "an empty day submits as none: {:?}",
        all_names(&mut app)
    );

    field(&mut app, "Due");
    app.harness().type_text("not a day");
    settle(&mut app);
    let ((), enabled) = submit(&mut app, "Pick date").unwrap();
    assert!(
        !enabled,
        "what does not read as a day keeps submit disabled"
    );
    assert!(reads(&mut app, "Not a day"), "{:?}", all_names(&mut app));

    // Closing the form keeps what was typed for next time.
    escape(&mut app);
    assert!(submit(&mut app, "Pick date").is_none(), "the form closed");
    choose_in(&mut app, "Book a haircut", Some("Plan"), "Pick date…");
    let shown = accessible(&mut app)
        .into_iter()
        .find(|node| node.role == ui::a11y::Role::TextInput && node.name.as_deref() == Some("Due"))
        .and_then(|node| node.value);
    assert_eq!(
        shown.as_deref(),
        Some("not a day"),
        "the view state kept the typing"
    );

    field(&mut app, "Due");
    // Its caret is at the end of what it kept.
    app.harness().key("End");
    for _ in "not a day".chars() {
        app.harness().key("Backspace");
    }
    app.harness().type_text("2026-07-20");
    settle(&mut app);
    let ((), enabled) = submit(&mut app, "Pick date").unwrap();
    assert!(enabled, "the day reads: {:?}", all_names(&mut app));
    // Enter is the form's submit.
    app.harness().key("Enter");
    settle(&mut app);
    assert!(
        submit(&mut app, "Pick date").is_none(),
        "submit closed the form"
    );
    assert!(
        reads(&mut app, "Jul 20"),
        "the task is due on the day it was picked: {:?}",
        all_names(&mut app)
    );
}

#[test]
fn the_task_pages_assignee_opens_the_people_to_pick_from() {
    let _settled = ui::motion::testing::settled();
    let mut app = staged(DESKTOP);
    open_place(&mut app, "Today");
    let row = bounds_of(&mut app, "Book a haircut", None).expect("the task shows");
    click(&mut app, row.center());
    // The page keeps one person field for who does the task, showing nobody yet.
    let chip = bounds_of(&mut app, "No one", Some(ui::a11y::Role::Button)).unwrap_or_else(|| {
        panic!(
            "the page offers who does the task: {:?}",
            all_names(&mut app)
        )
    });
    click(&mut app, chip.center());
    let names = all_names(&mut app);
    assert!(
        names.iter().any(|name| name == "Me"),
        "the field opened the people to pick from: {names:?}"
    );
}

#[test]
fn shots() {
    let Some(dir) = std::env::var_os("TILO_FORMS_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _settled = ui::motion::testing::settled();
    for (size, viewport) in [("desktop", DESKTOP), ("phone", PHONE)] {
        for (shade, theme) in [("light", ui::Theme::light()), ("dark", ui::Theme::dark())] {
            let mut app = staged(viewport);
            app.harness().set_theme(theme);
            settle(&mut app);
            let name = |state: &str| dir.join(format!("{state}-{size}-{shade}.png"));
            if size == "phone" {
                // The inbox's list is the window on a phone; its rows are the tasks.
                settle(&mut app);
            }
            choose_in(&mut app, "Book a haircut", Some("Plan"), "Pick date…");
            app.harness().render_png(&name("snooze"));
            field(&mut app, "Due");
            app.harness().type_text("next friday");
            settle(&mut app);
            app.harness().render_png(&name("snooze-typed"));
            escape(&mut app);
            choose(&mut app, "Book a haircut", "Assign");
            app.harness().render_png(&name("assign"));
        }
    }
}
