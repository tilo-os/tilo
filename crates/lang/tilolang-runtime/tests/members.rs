//! Who is in the workspace, end to end: `members(r)`, `p.kind()` and
//! `p.role()` read what the host says the membership is, follow it live, and feed a rich
//! input's `@` drawer.

#[cfg(test)]
mod cases {
    use std::rc::Rc;

    use crate::support::*;
    use tilolang_runtime::members::Member;
    use tilolang_runtime::{Actor, ResourceRef, Runtime, Value};

    const SOURCE: &str = r#"app so.tilo.workspaces "Workspaces"

type Workspace {
    topic: Text
    lines: Collection<Line>
}

type Line {
    text: Text
    author: Actor
}

default view workspace for Workspace

action write(r: Workspace, text: Text) {
    r.lines.insert(Line(text: text, author: invoker))
}

fn kind_of(p: Actor) -> Text {
    if p.kind() == .agent { "agent" } else { "person" }
}

view workspace(r: Workspace) {
    state draft: RichText = RichText("")
    page {
        for p in members(r) {
            text("in {p.name()} {kind_of(p)} {p.role() ?? "no role"}")
        }
        for p in members(r) {
            text("reads {p.name()}")
        }
        rich_input(bind: draft, speakers: speakers(r.lines))
    }
}

/// Who each member is: an agent by its own id, and a person by none.
view agents(r: Workspace) {
    page {
        for p in members(r) {
            if p.agent() == "" {
                text("person {p.name()}")
            } else {
                text("agent {p.agent()}")
            }
        }
    }
}

/// The same conversation's people, at most the two newest: a view says how many it offers.
view two(r: Workspace) {
    state draft: RichText = RichText("")
    page {
        rich_input(bind: draft, speakers: speakers(r.lines, 2))
    }
}
"#;

    fn ada() -> Actor {
        person("ada")
    }

    fn bo() -> Actor {
        person("bo")
    }

    fn planner() -> Actor {
        agent("planner")
    }

    /// What a window calls its members when a test names them by their ids: the sample people
    /// and the workspace agent as this membership wrote them, never another spelling of them.
    struct Given;

    impl tilolang_runtime::NameHost for Given {
        fn name(&self, who: &Actor) -> Option<String> {
            Some(who.id().to_owned())
        }
    }

    /// Two people and an agent, as a workspace's membership records them.
    fn membership() -> Vec<Member> {
        vec![
            Member::person("ada", tilo_actions::policy::Role::Owner),
            Member::person("bo", tilo_actions::policy::Role::Editor),
            Member::agent("planner", "ada"),
        ]
    }

    fn setup() -> (Runtime, App, ResourceRef, ResourceRef) {
        let app = App::compile(SOURCE, &[]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        // Named as this test's workspace names its people and its agent: by what the test gave
        // each of them.
        rt.set_name_host(Given);
        app.load(&rt);
        let open = rt.create("Workspace").unwrap();
        let private = rt.create("Workspace").unwrap();
        (rt, app, open, private)
    }

    fn texts(v: &tilolang_runtime::ViewInstance, prefix: &str) -> Vec<String> {
        of_kind(v.tree(), "ui.Text")
            .into_iter()
            .map(|t| text_prop(t, "value"))
            .filter(|t| t.starts_with(prefix))
            .collect()
    }

    fn people(v: &tilolang_runtime::ViewInstance, prop: &str) -> Vec<String> {
        let inputs = of_kind(v.tree(), "ui.RichInput");
        let input = inputs.first().expect("the view has its rich input");
        match input.props.get(prop) {
            Some(Value::List(items)) => items
                .iter()
                .map(|item| match item {
                    Value::Actor(who) => who.id().to_owned(),
                    other => panic!("{prop} holds {other:?}"),
                })
                .collect(),
            other => panic!("{prop} is {other:?}"),
        }
    }

    tilo_test_env::scenario! {
        fn members_are_read_from_the_workspace_and_its_conversations;

        phase the_workspaces_members_are_its_people_and_agents_with_their_kind_and_role;
        {
            let (rt, app, open, _) = setup();
            stage_members(&rt, membership(), None);
            let v = rt
                .open_view(&ada(), &app.view("workspace"), vec![Value::resource(&open)])
                .unwrap();
            assert_eq!(
                texts(&v, "in "),
                [
                    "in ada person owner",
                    "in bo person editor",
                    "in planner agent no role",
                ]
            );
            assert_eq!(
                texts(&v, "reads "),
                ["reads ada", "reads bo", "reads planner"],
                "without grants that narrow it, every member reads the workspace's resources"
            );
        }

        phase an_agent_member_reads_its_id_and_a_person_reads_none;
        {
            let (rt, app, open, _) = setup();
            stage_members(&rt, membership(), None);
            let v = rt
                .open_view(&ada(), &app.view("agents"), vec![Value::resource(&open)])
                .unwrap();
            assert_eq!(
                texts(&v, ""),
                ["person ada", "person bo", "agent planner"],
                "the agent by its own id, whatever it is called, and a person by none"
            );
        }

        phase members_of_a_resource_are_those_its_grants_let_read_it;
        {
            let (rt, app, open, private) = setup();
            let hidden = private.clone();
            stage_members(&rt,
                membership(),
                Some(Rc::new(move |who: &Actor, r: &ResourceRef| {
                    *r != hidden || who.id() == "ada"
                })),
            );
            let on = |r: &ResourceRef| {
                rt.open_view(&ada(), &app.view("workspace"), vec![Value::resource(r)])
                    .unwrap()
            };
            assert_eq!(texts(&on(&open), "reads ").len(), 3);
            assert_eq!(texts(&on(&private), "reads "), ["reads ada"]);
            assert_eq!(
                people(&on(&private), "people"),
                ["ada"],
                "the drawer offers only who can read what the mention lands in"
            );
        }

        phase a_view_follows_membership_as_it_changes;
        {
            let (rt, app, open, _) = setup();
            stage_members(&rt, membership()[..1].to_vec(), None);
            let mut v = rt
                .open_view(&ada(), &app.view("workspace"), vec![Value::resource(&open)])
                .unwrap();
            assert_eq!(texts(&v, "in "), ["in ada person owner"]);
            stage_members(&rt, membership(), None);
            v.poll_patches().unwrap();
            assert_eq!(texts(&v, "in ").len(), 3, "a member admitted shows at once");
            assert_eq!(people(&v, "people"), ["ada", "bo", "planner"]);
            let mut changed = membership();
            changed.remove(1);
            if let Some(ada) = changed.first_mut() {
                ada.role = Some(tilo_actions::policy::Role::Editor);
            }
            stage_members(&rt, changed, None);
            v.poll_patches().unwrap();
            assert_eq!(
                texts(&v, "in "),
                ["in ada person editor", "in planner agent no role"],
                "a removal and a role change show at once"
            );
        }

        phase the_drawer_offers_the_conversations_people_newest_first;
        {
            let (rt, app, open, _) = setup();
            stage_members(&rt, membership(), None);
            let write = app.action("write");
            let mut v = rt
                .open_view(&ada(), &app.view("workspace"), vec![Value::resource(&open)])
                .unwrap();
            for who in [bo(), planner(), ada(), bo()] {
                rt.invoke_action(
                    &who,
                    (
                        write.as_str(),
                        vec![Value::resource(&open), Value::text("hello")],
                    ),
                )
                .unwrap();
            }
            v.poll_patches().unwrap();
            let speakers = people(&v, "speakers");
            assert_eq!(
                speakers.get(..3),
                Some(
                    &[
                        "bo".to_owned(),
                        "ada".to_owned(),
                        "planner".to_owned()
                    ][..]
                ),
                "newest first, each once: {speakers:?}"
            );
            assert_eq!(
                people(&v, "people"),
                ["ada", "bo", "planner"],
                "and the members under them"
            );
        }

        phase the_drawer_offers_as_many_people_as_the_view_asks_for;
        {
            let (rt, app, open, _) = setup();
            stage_members(&rt, membership(), None);
            let write = app.action("write");
            for who in [ada(), bo(), planner()] {
                rt.invoke_action(
                    &who,
                    (
                        write.as_str(),
                        vec![Value::resource(&open), Value::text("hello")],
                    ),
                )
                .unwrap();
            }
            let v = rt
                .open_view(&ada(), &app.view("two"), vec![Value::resource(&open)])
                .unwrap();
            assert_eq!(
                people(&v, "speakers"),
                ["planner", "bo"],
                "the two newest, though three spoke"
            );
        }

        phase who_spoke_is_read_from_a_bounded_window_of_the_conversations_items;
        {
            let (rt, app, open, _) = setup();
            stage_members(&rt, membership(), None);
            let write = app.action("write");
            let mut v = rt
                .open_view(&ada(), &app.view("workspace"), vec![Value::resource(&open)])
                .unwrap();
            rt.invoke_action(
                &bo(),
                (
                    write.as_str(),
                    vec![Value::resource(&open), Value::text("the first word")],
                ),
            )
            .unwrap();
            for _ in 0..60 {
                rt.invoke_action(
                    &ada(),
                    (
                        write.as_str(),
                        vec![Value::resource(&open), Value::text("and on")],
                    ),
                )
                .unwrap();
            }
            v.poll_patches().unwrap();
            assert_eq!(
                people(&v, "speakers"),
                ["ada"],
                "who spoke longer ago than the last items is a member like any other: the drawer's \
             cost is the window, never the length of the conversation"
            );
        }

        phase serving_the_members_root_again_runs_no_view_again;
        {
            let (rt, app, open, _) = setup();
            stage_members(&rt, membership(), None);
            let mut v = rt
                .open_view(&ada(), &app.view("workspace"), vec![Value::resource(&open)])
                .unwrap();
            v.poll_patches().unwrap();
            assert!(!v.woken(), "a view just run has nothing to run again for");
            // A host reads the workspace's members' resource again whenever anything may have
            // moved it: a view run again for the same members would leave the window a frame to
            // draw on every one, and the host would never rest.
            let root = tilolang_tilo::platform::workspace_members();
            let people: Vec<serde_json::Value> = membership()
                .iter()
                .map(|member| tilolang_runtime::value::to_json(&Value::Actor(member.who())).unwrap())
                .collect();
            let people = serde_json::json!({ "people": people });
            for _ in 0..3 {
                assert!(
                    !rt.set_reading(&root, &people.to_string()).unwrap(),
                    "the same members read again are no change"
                );
                assert!(!v.woken(), "serving the root it already serves changes no member");
            }
            stage_members(&rt, membership()[..1].to_vec(), None);
            assert!(v.woken(), "a change to the members runs the view again");
            v.poll_patches().unwrap();
            assert_eq!(texts(&v, "in "), ["in ada person owner"]);
        }
    }
}
