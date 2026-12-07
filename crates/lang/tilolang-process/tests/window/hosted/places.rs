//! A window's places are offered wherever its actions are: the Calendar's root publishes its
//! week, month, day, agenda and tasks, all its calendars and each list of its tasks, as actions
//! labelled in the reader's language. The launcher, the palette and an agent invoke the same one:
//! the person's own goes to the place, and an agent's is announced, its Show taking the window
//! there, so the page they look at never moves under them. What a window opens has places too:
//! one comparison of Diff & Merge opens at its merge, and the Database Client at its structure.

use super::{Session, agent_session, root_id};
use crate::change_marks::{Driven as _, action_id, flattened, settle};
use serde_json::Map;
use tilolang_tilo::runtime::Value;

const CALENDAR: &str = "so.tilo.calendar";

/// The Calendar's root, as the window publishes it.
fn root(app: &Session) -> String {
    format!("tl:{CALENDAR}:{}", root_id(app, CALENDAR))
}

/// The places the root offers to open the window at, as `(action, label)`, in the order the window
/// declares them.
fn offered(app: &mut Session) -> Vec<(String, String)> {
    let resource = root(app);
    offered_by(app, &resource)
}

/// The places `resource` offers to open the window at, as `(action, label)`.
fn offered_by(app: &mut Session, resource: &str) -> Vec<(String, String)> {
    let resources = app.harness().resources();
    flattened(&resources)
        .into_iter()
        .find(|published| published.id.as_str() == resource)
        .expect("the window publishes it")
        .actions
        .iter()
        .filter(|action| action.id.starts_with("show-"))
        .map(|action| (action.id.clone(), action.label.clone()))
        .collect()
}

/// The place the window's sidebar shows chosen, and the list of tasks it shows.
fn standing(app: &Session) -> (Value, Value) {
    let tree = app
        .instance()
        .instance()
        .root_tree()
        .expect("the window shows its root");
    let selected = |at: usize| {
        tree.of_kind("ui.NavList")
            .get(at)
            .and_then(|list| list.props.get("selected"))
            .cloned()
            .unwrap_or(Value::Unit)
    };
    let place = selected(0);
    let shell = tree
        .first_of_kind("ui.NavShell")
        .and_then(|shell| shell.props.get("title"))
        .cloned()
        .unwrap_or(Value::Unit);
    (place, shell)
}

/// Invoke the place `action` of the root, as `invoker` (the person when `None`).
fn open_at(app: &mut Session, invoker: Option<ui::tilo_actions::ActionInvoker>, action: &str) {
    let resource = root(app);
    open_place(app, invoker, &resource, action);
}

/// Press the Show of the notice that says an agent opened a place.
fn show(app: &mut Session) {
    let notice = ui::window_toolbar::notice().expect("the window's bar says what opened");
    let show = notice
        .actions
        .iter()
        .find(|action| action.name == "Show")
        .unwrap_or_else(|| panic!("the notice offers to show it: {notice:?}"));
    ui::window_toolbar::deliver(ui::window_toolbar::ToolbarEvent::Action {
        id: show.id.clone(),
    });
    settle(app);
}

/// Invoke the place `action` of `resource`, as `invoker` (the person when `None`).
fn open_place(
    app: &mut Session,
    invoker: Option<ui::tilo_actions::ActionInvoker>,
    resource: &str,
    action: &str,
) {
    let ambient = invoker.as_ref().map(|_| agent_session().1);
    app.invoke(invoker, ambient.as_ref(), resource, action, &Map::new())
        .unwrap_or_else(|error| panic!("{action}: {error}"));
    settle(app);
}

#[test]
fn the_calendar_offers_its_places_in_the_readers_words() {
    let mut app = Session::new(CALENDAR, "ada");
    settle(&mut app);
    let labels = |offered: Vec<(String, String)>| -> Vec<String> {
        offered.into_iter().map(|(_, label)| label).collect()
    };
    assert_eq!(
        labels(offered(&mut app)),
        [
            "Week",
            "Month",
            "Day",
            "Agenda",
            "Tasks",
            "Calendar accounts",
            "All calendars",
            "Task inbox",
            "Today's tasks",
            "Upcoming tasks",
            "Done tasks"
        ],
        "every place the window declares, as the launcher and the palette list them"
    );
    let mut german = Session::in_language(CALENDAR, "ada", "de-DE");
    settle(&mut german);
    assert_eq!(
        labels(offered(&mut german)),
        [
            "Woche",
            "Monat",
            "Tag",
            "Agenda",
            "Aufgaben",
            "Kalenderkonten",
            "Alle Kalender",
            "Aufgabeneingang",
            "Heutige Aufgaben",
            "Anstehende Aufgaben",
            "Erledigte Aufgaben"
        ],
        "in the words of a desktop that speaks German"
    );
}

#[test]
fn a_person_and_an_agent_open_the_window_at_a_place() {
    let _settled = ui::motion::testing::settled();
    let mut app = Session::new(CALENDAR, "ada");
    settle(&mut app);
    assert_eq!(
        standing(&app).0,
        Value::text("month"),
        "it opens on the month"
    );
    // The person picks Tasks from the launcher or the palette.
    open_at(&mut app, None, "show-tasks");
    assert_eq!(standing(&app).0, Value::text("tasks"));
    // An agent acting for her opens the task inbox, by the same action: it is announced.
    let (agent, _) = agent_session();
    open_at(&mut app, Some(agent.clone()), "show-inbox");
    assert_eq!(
        standing(&app),
        (Value::text("tasks"), Value::text("Today")),
        "the window stays where she is"
    );
    show(&mut app);
    assert_eq!(
        standing(&app),
        (Value::text("tasks"), Value::text("Inbox")),
        "the tasks, at the inbox"
    );
    open_at(&mut app, Some(agent), "show-week");
    assert_eq!(standing(&app).0, Value::text("tasks"));
    show(&mut app);
    assert_eq!(standing(&app).0, Value::text("week"));
}

const DIFFMERGE: &str = "so.tilo.diffmerge";
const DATABASE: &str = "so.tilo.db-client";

/// The page of the comparison the window's detail shows: the toolbar's Diff, Merge and Folders
/// segment it has chosen.
fn comparison_page(app: &Session) -> Value {
    let tree = app
        .instance()
        .instance()
        .detail_tree()
        .expect("the window shows the comparison");
    tree.first_of_kind("ui.ToggleGroup")
        .and_then(|group| group.props.get("selected"))
        .cloned()
        .unwrap_or(Value::Unit)
}

#[test]
fn a_comparison_opens_at_its_merge_from_outside_the_window() {
    let _settled = ui::motion::testing::settled();
    let mut app = Session::new(DIFFMERGE, "ada");
    settle(&mut app);
    let library = format!("tl:{DIFFMERGE}:{}", root_id(&app, DIFFMERGE));
    let load = action_id(&mut app, &library, "Load sample");
    app.invoke(None, None, &library, &load, &Map::new())
        .expect("the sample loads");
    settle(&mut app);
    let resources = app.harness().resources();
    let comparison = flattened(&resources)
        .into_iter()
        .find(|published| {
            published.id.as_str() != library
                && published.actions.iter().any(|a| a.id == "show-merging")
        })
        .expect("the comparison offers its places")
        .id
        .as_str()
        .to_owned();
    assert_eq!(
        offered_by(&mut app, &comparison)
            .into_iter()
            .map(|(_, label)| label)
            .collect::<Vec<_>>(),
        ["Two-way diff", "Three-way merge", "Folder comparison"],
    );
    assert!(
        app.instance().instance().detail_tree().is_none(),
        "loading it from outside leaves the window on its library"
    );
    // An agent opens the comparison at its merge: Show opens it there.
    let (agent, _) = agent_session();
    open_place(&mut app, Some(agent), &comparison, "show-merging");
    assert!(
        app.instance().instance().detail_tree().is_none(),
        "announced"
    );
    show(&mut app);
    assert_eq!(comparison_page(&app), Value::Int(1), "at the merge");
    // While it shows, it goes to another of its pages, and back.
    open_place(&mut app, None, &comparison, "show-folders");
    assert_eq!(comparison_page(&app), Value::Int(2), "at the folders");
    open_place(&mut app, None, &comparison, "show-diff");
    assert_eq!(comparison_page(&app), Value::Int(0), "at the two-way diff");
}

/// The view the person's own database window shows, by its case's id in the app's ids lock.
fn database_view(app: &Session) -> String {
    let host = app.instance_host();
    let runtime = host.runtime();
    let database = host.root_of(DATABASE).expect("the database root");
    let Ok(Value::List(sessions)) = runtime.read(&database, "sessions") else {
        panic!("the database lists its windows");
    };
    let [Value::Ref(session)] = sessions.as_slice() else {
        panic!("one window: {sessions:?}");
    };
    match runtime.read(&session.target, "tab") {
        Ok(Value::Enum(tab)) => tab.variant,
        other => panic!("the window's view: {other:?}"),
    }
}

#[test]
fn the_database_client_opens_at_any_of_its_views() {
    let _settled = ui::motion::testing::settled();
    let mut app = Session::new(DATABASE, "ada");
    settle(&mut app);
    let database = format!("tl:{DATABASE}:{}", root_id(&app, DATABASE));
    assert_eq!(
        offered_by(&mut app, &database),
        [
            ("show-query".to_owned(), "Query editor".to_owned()),
            ("show-data".to_owned(), "Table rows".to_owned()),
            ("show-structure".to_owned(), "Table structure".to_owned()),
        ],
    );
    // `Tab.structure` and `Tab.query` in `apps/tl/db-client/app.ids`.
    open_place(&mut app, None, &database, "show-structure");
    assert_eq!(database_view(&app), "wfq2ds6s", "at the structure");
    let (agent, _) = agent_session();
    open_place(&mut app, Some(agent), &database, "show-query");
    assert_eq!(database_view(&app), "wfq2ds6s", "announced");
    show(&mut app);
    assert_eq!(database_view(&app), "mj57ytfw", "at the query editor");
}

const PRIVATE: &str = "so.tilo.lang.private-places";

/// What Ada writes on the shelf with the action labelled `label` (a note or a card) called
/// `title`, by the id the shelf publishes it under once it holds it.
fn written(ada: &mut Session, label: &str, title: &str) -> String {
    let shelf = format!("tl:{PRIVATE}:{}", root_id(ada, PRIVATE));
    let before: Vec<String> = flattened(&ada.harness().resources())
        .into_iter()
        .map(|published| published.id.as_str().to_owned())
        .collect();
    let add = action_id(ada, &shelf, label);
    let mut named = Map::new();
    named.insert("title".into(), title.into());
    ada.invoke(None, None, &shelf, &add, &named)
        .unwrap_or_else(|error| panic!("Ada writes {title}: {error}"));
    settle(ada);
    flattened(&ada.harness().resources())
        .into_iter()
        .find(|published| {
            !before.contains(&published.id.as_str().to_owned())
                && published.actions.iter().any(|a| a.id == "show-back")
        })
        .unwrap_or_else(|| panic!("{title} offers its places to Ada"))
        .id
        .as_str()
        .to_owned()
}

/// A place opens only on a resource its caller reads: Ada's note is hers alone, so Bo naming it,
/// at a place its window declares, is refused, though Ada opens it there herself. A card everyone
/// reads opens there for Bo by the same action.
#[test]
fn a_place_of_a_record_private_to_another_member_is_refused() {
    use tilolang_process::testing::Bus;
    use ui::tilo_actions::MemberId;
    let bus = std::rc::Rc::new(Bus::default());
    bus.member(MemberId::person("ada"), "Ada");
    bus.member(MemberId::person("bo"), "Bo");
    let route = collaboration::RouteSpec::app(PRIVATE, uuid::Uuid::new_v4());
    let mut ada = Session::on_bus(&bus, &route, super::spec_of(&route, "ada"));
    let mut bo = Session::on_bus(&bus, &route, super::spec_of(&route, "bo"));
    let note = written(&mut ada, "Add note…", "Diary");
    let card = written(&mut ada, "Add card…", "Menu");
    open_place(&mut ada, None, &note, "show-back");
    settle(&mut bo);
    open_place(&mut bo, None, &card, "show-back");
    let refused = bo.invoke(None, None, &note, "show-back", &Map::new());
    assert!(
        refused.is_err(),
        "Bo does not read Ada's note, so it opens nowhere for him: {refused:?}"
    );
}
