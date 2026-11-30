//! Field edits on the person's own record, bound by path in a view of their
//! own, published beside the app's resource with its verbs, changed only by
//! their person whatever their role in the workspace, checked by the model's
//! invariants and recorded in the record's history.

use tilo_action_policy::Role;
use tilo_app::prelude::*;
use tilo_app_test_host::TestApp;

#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Board {
    pub title: String,
}

#[resource(
    kind = "test.board",
    app = "so.tilo.test-board",
    catalogue = "tests/locales"
)]
impl Board {
    /// Retitle the board.
    #[action]
    pub fn retitle(&mut self, title: String) {
        self.title = title;
    }
}

/// What the person plays: their own record.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Playback {
    /// Play the next video by itself.
    pub autoplay: bool,
    pub muted: Set<String>,
}

#[resource(
    kind = "test.playback",
    app = "so.tilo.test-board",
    catalogue = "tests/locales"
)]
impl Playback {
    /// Mute a channel.
    #[action]
    pub fn mute(&mut self, channel: String) {
        self.muted.insert(channel);
    }
    /// Unmute every channel.
    #[action(destructive)]
    pub fn unmute_all(&mut self) {
        self.muted = Set::default();
    }
}

pub(super) struct BoardApp;

impl ResourceApp for BoardApp {
    type Resource = Board;
    const ID: &'static str = "so.tilo.test-board";
    const TITLE: &'static str = "Board";
    const PERSON_RESOURCES: &'static [PersonKind] = &[PersonKind::profile::<Playback>()];

    fn view(cx: &mut ViewCx<Board>) -> Element {
        let mut column = Column::new();
        if let Some(playback) = cx.profile_resource::<Playback>()
            && let Some(part) = cx.record(&playback, |cx| {
                Box::new(Column::new().push(Box::new(
                    cx.checkbox("Autoplay", Playback::paths().autoplay),
                )))
            })
        {
            column = column.push(part);
        }
        Box::new(column)
    }
}

/// Ada, by her root public key.
fn ada() -> String {
    "ad".repeat(32)
}

fn checkbox(app: &mut TestApp<BoardApp>, field: &str) -> String {
    app.harness()
        .targets()
        .keys()
        .find(|name| name.as_str() == field)
        .cloned()
        .expect("the field's control")
}

/// The person's records the window publishes, by their address.
fn person_records<A: ResourceApp>(app: &mut TestApp<A>) -> Vec<String> {
    app.harness().relayout();
    let mut records: Vec<String> = app
        .agent_surface()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["resource"].as_str())
        .filter(|resource| resource.starts_with("person:"))
        .map(str::to_owned)
        .collect();
    records.sort();
    records.dedup();
    records
}

fn published<A: ResourceApp>(app: &mut TestApp<A>, resource: &str) -> Vec<String> {
    let mut actions: Vec<String> = app
        .agent_surface()
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["resource"] == resource)
        .map(|row| row["action"].as_str().unwrap().to_owned())
        .collect();
    actions.sort();
    actions
}

tilo_test_env::scenario! {
    fn another_record_is_published_and_edited_beside_the_apps_own;

    phase the_persons_record_is_edited_by_path_as_the_person_whatever_their_role;
    {
        // Her own workspace keeps the record; the board is another workspace's, whose window
        // reads it there and changes it there.
        let mut app = TestApp::<BoardApp>::for_person(&ada()).unwrap();
        app.settle();
        let control = checkbox(&mut app, "autoplay");
        app.harness().click_named(&control).unwrap();
        app.settle();
        let playback = app.profile_resource::<Playback>().unwrap();
        assert!(playback.with(|state| state.autoplay));

        let actions = published(&mut app, "person:test.playback");
        for expected in ["field-edit", "mute", "undo", "redo"] {
            assert!(
                actions.iter().any(|action| action == expected),
                "{expected} in {actions:?}"
            );
        }
        app.call_on(
            "person:test.playback",
            "mute",
            serde_json::json!({ "channel": "news" }),
        )
        .unwrap();
        app.settle();
        assert!(playback.with(|state| state.muted.contains(&"news".to_owned())));

        // Recorded in the record's history, one step of the person's each.
        app.call_on("person:test.playback", "undo", serde_json::json!({}))
            .unwrap();
        app.settle();
        assert!(playback.with(|state| state.muted.is_empty()));
        app.call_on("person:test.playback", "undo", serde_json::json!({}))
            .unwrap();
        app.settle();
        assert!(!playback.with(|state| state.autoplay));

        // Someone else in the workspace does not change it; software acting for
        // the person does: the agent her device handed its session to, which carries
        // what that hands an agent in her workspace.
        let helper = || {
            tilo_actions::ActionInvoker::admitted(&tilo_actions::Acting::handed_agent(
                "helper",
                ada(),
            ))
        };
        let bob = tilo_actions::ActionInvoker::person("b0".repeat(32));
        assert!(
            app.call_by(
                bob,
                "person:test.playback",
                "mute",
                serde_json::json!({ "channel": "sports" }),
            )
            .is_err()
        );
        app.call_by(
            helper(),
            "person:test.playback",
            "mute",
            serde_json::json!({ "channel": "music" }),
        )
        .unwrap();
        app.settle();
        assert!(playback.with(|state| state.muted.contains(&"music".to_owned())));
        assert!(!playback.with(|state| state.muted.contains(&"sports".to_owned())));

        // An agent of hers with no grant in her workspace acts for her here too: the window
        // passes its call on, and her workspace refuses it, as it does another person's agent
        // claiming to act for her.
        for ungranted in [
            tilo_actions::ActionInvoker::agent("scout", ada()).acting_for(ada()),
            tilo_actions::ActionInvoker::agent("helper", "b0".repeat(32)).acting_for(ada()),
        ] {
            app.call_by(
                ungranted,
                "person:test.playback",
                "mute",
                serde_json::json!({ "channel": "games" }),
            )
            .unwrap();
            app.settle();
            assert!(!playback.with(|state| state.muted.contains(&"games".to_owned())));
        }

        // The agent's step is the agent's: the agent's undo takes it back.
        app.call_by(
            helper(),
            "person:test.playback",
            "undo",
            serde_json::json!({}),
        )
        .unwrap();
        app.settle();
        assert!(playback.with(|state| state.muted.is_empty()));

        // A change with no call behind it is the window's person's own, never the agent's that
        // acted before: the agent has nothing to undo, and the person's undo takes it back.
        let control = checkbox(&mut app, "autoplay");
        app.harness().click_named(&control).unwrap();
        app.settle();
        assert!(playback.with(|state| state.autoplay));
        assert!(
            app.call_by(
                helper(),
                "person:test.playback",
                "undo",
                serde_json::json!({}),
            )
            .is_err()
        );
        app.call_on("person:test.playback", "undo", serde_json::json!({}))
            .unwrap();
        app.settle();
        assert!(!playback.with(|state| state.autoplay));

        // A viewer of the workspace still changes their own record.
        app.set_role(Role::Viewer);
        app.harness().relayout();
        let control = checkbox(&mut app, "autoplay");
        app.harness().click_named(&control).unwrap();
        app.settle();
        assert!(playback.with(|state| state.autoplay));
        assert!(app.invoke(Board::RETITLE.with("not theirs")).is_err());
    }

    phase a_verb_of_the_persons_record_is_undoable_and_decided_where_it_is_kept;
    // A verb of the person's own record keeps what it does: a destructive one
    // Undo takes back is undoable, so it runs at once and asks nothing, and it
    // needs what it declares. The person's own workspace holds the record and
    // grants it them as its owner; the board's roles do not check it.
    {
        let mut app = TestApp::<BoardApp>::for_person(&ada()).unwrap();
        let resources = app.harness().resources();
        let descriptor = tilo_actions::api::survey(&resources)
            .into_iter()
            .find(|descriptor| {
                descriptor.address.resource.as_str() == "person:test.playback"
                    && descriptor.address.action == "unmute-all"
            })
            .expect("the person's record publishes its verbs");
        let contract = &descriptor.contract;
        assert_eq!(contract.kind, tilo_actions::ActionKind::Undoable);
        assert!(contract.can_be_undone());
        assert_eq!(
            contract.advertised_confirmation(),
            tilo_actions::ConfirmationPolicy::None
        );
        assert_eq!(contract.validate_declaration(), Vec::<String>::new());
        assert_eq!(contract.need().kind, tilo_actions::ActionKind::Undoable);

        let playback = app.profile_resource::<Playback>().unwrap();
        app.call_on(
            "person:test.playback",
            "mute",
            serde_json::json!({ "channel": "news" }),
        )
        .unwrap();
        // A viewer of the workspace runs it on their own record, unasked, and Undo
        // takes it back.
        app.set_role(Role::Viewer);
        app.call_on("person:test.playback", "unmute-all", serde_json::json!({}))
            .unwrap();
        assert_eq!(app.asking(), None);
        app.settle();
        assert!(playback.with(|state| state.muted.is_empty()));
        app.call_on("person:test.playback", "undo", serde_json::json!({}))
            .unwrap();
        app.settle();
        assert!(playback.with(|state| state.muted.contains(&"news".to_owned())));
    }

    phase declared_records_are_published_and_committed_though_no_view_shows_them;
    {
        let mut app = TestApp::<DeclaringApp>::for_person(&ada()).unwrap();
        // The person record of playback is declared and kept open.
        assert_eq!(person_records(&mut app), ["person:test.playback"]);
        app.call_on(
            "person:test.playback",
            "mute",
            serde_json::json!({ "channel": "news" }),
        )
        .unwrap();
        app.settle();
        let playback = app.profile_resource::<Playback>().unwrap();
        assert!(playback.with(|state| state.muted.contains(&"news".to_owned())));

        let report = tilo_app::framework::headless::surface_report::<DeclaringApp>();
        let kinds: Vec<&str> = report["resources"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|surface| surface["kind"].as_str())
            .collect();
        for kind in ["test.board", "test.playback"] {
            assert!(kinds.contains(&kind), "{kind} in {kinds:?}");
        }
    }
}

/// Keeps its person record, though its view shows nothing of it.
struct DeclaringApp;

impl ResourceApp for DeclaringApp {
    type Resource = Board;
    const ID: &'static str = "so.tilo.test-board-declaring";
    const TITLE: &'static str = "Board";

    fn view(_cx: &mut ViewCx<Board>) -> Element {
        Box::new(Column::new())
    }

    fn resources(resources: &mut Resources<'_>) {
        resources.profile_resource::<Playback>();
    }
}
