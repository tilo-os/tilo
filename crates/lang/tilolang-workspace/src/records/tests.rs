//! tilolang Tasks' record as this device's own roles read and change it ([`Opened`]), over a
//! store held in this process ([`LocalPort`]): the same host, packages, publication and paging
//! the workspace service runs for a record no window has open, with no workspace service around
//! it.
//!
//! What runs here is what an agent or a person's `tilo do` reaches through the dispatch: a task
//! made through a published action, the rows the record lists a level at a time, and what an
//! action on it costs.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    reason = "in a test these are the assertion, not a hazard"
)]

mod action_cost;
mod kept_reading;
mod members_root;
mod task_listing;
mod task_reads;

use std::rc::Rc;

use serde_json::Value as Json;
use tilo_actions::{ActionAddress, ActionContext, ActionInvoker, ActionOutput};
use tilolang_tilo::naming::{package_resource_id, resource_id};

use super::{LocalPort, Opened, ResourceStore, built_in, member};

/// The app: tilolang Tasks, one of the packages built into this build.
const APP: &str = "so.tilo.tasks";

/// The person whose workspace it is, and who acts in it.
const PERSON: &str = "ada";

/// Tasks' record of a workspace, opened as the workspace service opens it.
struct Tasks {
    opened: Opened,
    /// The published id of the workspace's tasks: the resource every task is listed under.
    root: String,
}

impl Tasks {
    /// An empty workspace's record, its tasks made as a launcher opening the app makes them.
    fn founded() -> Self {
        let packages = built_in(APP)
            .expect("the built-in packages compile")
            .expect("Tasks is built into this build");
        let store = ResourceStore::new(Rc::new(LocalPort::in_memory()));
        let mut opened = Opened::open(
            store,
            &packages,
            member(tilo_actions::MemberId::person(PERSON)),
            None,
        )
        .expect("the record opens");
        let root = opened.open_root().expect("the tasks are made");
        Self {
            root: resource_id(APP, &root.id_string()),
            opened,
        }
    }

    /// Run the published action `address` with `arguments` as the person, as the dispatch hands
    /// it to the record: what it answered.
    fn invoke(&mut self, address: &ActionAddress, arguments: &Json) -> ActionOutput {
        let Json::Object(arguments) = arguments else {
            panic!("an action's arguments are named: {arguments}");
        };
        self.opened
            .invoke_published(
                address,
                arguments,
                &ActionInvoker::person(PERSON),
                &ActionContext::default(),
            )
            .unwrap_or_else(|error| panic!("{address:?} runs: {error:?}"))
    }

    /// Add the task `title` through the tasks' own `new_task`: the published id of the task it
    /// made.
    fn new_task(&mut self, title: &str) -> String {
        let address = ActionAddress::new(self.root.clone(), "new_task");
        let output = self.invoke(&address, &serde_json::json!({ "title": title }));
        output
            .resources
            .first()
            .cloned()
            .unwrap_or_else(|| panic!("new_task names the task it made: {output:?}"))
    }

    /// Add every task of `titles` at once through the package's `new_tasks`, as an import lands a
    /// list of them.
    fn new_tasks(&mut self, titles: &[String]) {
        let address = ActionAddress::new(package_resource_id(APP), "new_tasks");
        self.invoke(&address, &serde_json::json!({ "titles": titles }));
    }

    /// The rows the record lists under its tasks.
    fn under_tasks(&self) -> usize {
        self.opened
            .rows()
            .iter()
            .filter(|row| row.parent_resource == self.root)
            .count()
    }
}

#[test]
fn record_page_keeps_visible_rows_and_a_real_empty_result() {
    use super::provided::provider_page;
    use tilo_actions::remote::CatalogueQuery;
    let mut tasks = Tasks::founded();
    let under = CatalogueQuery {
        parent_resource: Some(tasks.root.clone()),
        ..CatalogueQuery::default()
    };
    let empty = provider_page(APP, Some(tasks.opened.page(&under))).unwrap();
    assert!(empty.exhausted && empty.rows.is_empty() && empty.unavailable.is_none());
    let task = tasks.new_task("Check the tide table");
    let listed = provider_page(APP, Some(tasks.opened.page(&under))).unwrap();
    assert!(!listed.rows.is_empty());
    assert!(
        listed
            .rows
            .iter()
            .all(|row| row.resource.id == task && row.provider == APP)
    );
    let absent = CatalogueQuery {
        needle: "nonexistentmarker".into(),
        ..under
    };
    let page = provider_page(APP, Some(tasks.opened.page(&absent))).unwrap();
    assert!(page.exhausted && page.rows.is_empty() && page.unavailable.is_none());
}

/// Compare the same viewer's live presentation with the directory's answers.
/// Keep checking after a stale label so both directions run.
fn compare_offer(
    opened: &Opened,
    parent: &str,
    item: &str,
    action: &str,
    expected: &str,
    failures: &mut Vec<String>,
) {
    use tilo_actions::remote::CatalogueQuery;
    let address = ActionAddress::new(item, action);
    let exact = opened.page(&CatalogueQuery {
        target: Some(address.clone()),
        ..CatalogueQuery::default()
    });
    let level = opened.page(&CatalogueQuery {
        parent_resource: Some(parent.to_owned()),
        max_results: 256,
        ..CatalogueQuery::default()
    });
    let named = opened.page(&CatalogueQuery {
        action: Some(action.to_owned()),
        max_results: 256,
        ..CatalogueQuery::default()
    });
    let offered = opened.host.offered_reading(item, action);
    let presented = opened.host.presentation_reading(item, action);
    if let Some((shown, reading)) = &presented {
        assert!(shown.availability.is_none());
        let (full, dependencies) = offered.as_ref().unwrap();
        assert_eq!(shown.label, full.label);
        assert_eq!(shown.icon, full.icon);
        for field in &reading.reads {
            assert!(dependencies.reads.contains(field));
        }
    }
    if action == "set_priority_low" {
        assert!(
            offered
                .and_then(|(presentation, _)| presentation.label)
                .is_none()
        );
    } else {
        let (presentation, reading) = offered.expect("the action presents on this item");
        assert_eq!(presentation.label.as_deref(), Some(expected), "{action}");
        assert!(!reading.reads.is_empty(), "{action} depends on its item");
        assert!(!presented.unwrap().1.reads.is_empty());
    }
    for (route, page) in [("exact", exact), ("level", level), ("action", named)] {
        let descriptor = page
            .rows
            .iter()
            .filter_map(|row| row.action.as_ref())
            .find(|d| d.address == address)
            .expect("the viewer is offered the action");
        if descriptor.action_label != expected {
            failures.push(format!(
                "{route} {action}: expected {expected}, got {}",
                descriptor.action_label
            ));
        }
    }
}

#[test]
fn task_offers_follow_the_readers_words() {
    use tilolang_tilo::tilolang::messages::module_word_key;

    struct German;

    impl tilolang_tilo::runtime::Words for German {
        fn add(&self, _: &[(String, String)]) {}

        fn add_used(&self, _: &[(String, String)]) {}

        fn word(&self, key: &str, _: &[(String, String)], source: &str) -> String {
            match key.rsplit_once('.') {
                Some((_, word)) if word == module_word_key("w-complete") => "Abschließen",
                Some((_, word)) if word == module_word_key("w-reopen") => "Wieder öffnen",
                _ => source,
            }
            .to_owned()
        }
    }

    let mut tasks = Tasks::founded();
    tasks.opened.host.set_words(German);
    let item = tasks.new_task("Deckel zählen");
    let mut failures = Vec::new();
    for label in ["Abschließen", "Wieder öffnen"] {
        compare_offer(
            &tasks.opened,
            &tasks.root,
            &item,
            "check",
            label,
            &mut failures,
        );
        tasks.invoke(&ActionAddress::new(&item, "check"), &serde_json::json!({}));
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn task_offers_follow_the_address_when_titles_match() {
    use tilo_actions::remote::{CatalogueQuery, expand};

    let mut tasks = Tasks::founded();
    let first = ActionAddress::new(tasks.new_task("Check the loader"), "check");
    let second = ActionAddress::new(tasks.new_task("Check the loader"), "check");
    let query = CatalogueQuery {
        action: Some("check".into()),
        by_resource: true,
        max_results: 256,
        ..CatalogueQuery::default()
    };
    for expected in ["Reopen", "Complete"] {
        tasks.invoke(&second, &serde_json::json!({}));
        let rows = expand(tasks.opened.page(&query).rows);
        for (address, label) in [(&first, "Complete"), (&second, expected)] {
            let offer = rows
                .iter()
                .filter_map(|row| row.action.as_ref())
                .find(|a| a.address == *address)
                .unwrap();
            assert_eq!(offer.action_label, label);
            let matching = tasks.opened.page(&CatalogueQuery {
                target: Some(address.clone()),
                needle: label.into(),
                ..CatalogueQuery::default()
            });
            assert_eq!(matching.rows[0].action.as_ref(), Some(offer));
        }
    }
    let wrong = ActionAddress::new(tasks.root, "check");
    assert!(tasks.opened.offered(&wrong).is_none());
}

#[test]
fn task_offers_follow_completion_on_the_same_item() {
    let mut tasks = Tasks::founded();
    let item = tasks.new_task("Count lids");
    let mut failures = Vec::new();
    for (state, expected) in [
        ("backlog", "Complete"),
        ("done", "Reopen"),
        ("cancelled", "Reopen"),
        ("todo", "Complete"),
    ] {
        if state != "backlog" {
            tasks.invoke(
                &ActionAddress::new(item.clone(), "set_status"),
                &serde_json::json!({"status":state}),
            );
        }
        compare_offer(
            &tasks.opened,
            &tasks.root,
            &item,
            "check",
            expected,
            &mut failures,
        );
        compare_offer(
            &tasks.opened,
            &tasks.root,
            &item,
            "set_priority_low",
            "Low",
            &mut failures,
        );
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn note_offers_follow_pinning_on_the_same_item() {
    let app = "so.tilo.notes";
    let packages = built_in(app).unwrap().unwrap();
    let mut opened = Opened::open(
        ResourceStore::new(Rc::new(LocalPort::in_memory())),
        &packages,
        member(tilo_actions::MemberId::person(PERSON)),
        None,
    )
    .unwrap();
    let root = resource_id(app, &opened.open_root().unwrap().id_string());
    let mut notes = Tasks { opened, root };
    let made = notes.invoke(
        &ActionAddress::new(notes.root.clone(), "new_note"),
        &serde_json::json!({"title":"Loading plan"}),
    );
    let item = made.resources.first().unwrap();
    let mut failures = Vec::new();
    for (step, expected) in ["Pin", "Unpin", "Pin"].into_iter().enumerate() {
        if step > 0 {
            notes.invoke(
                &ActionAddress::new(item.clone(), "pin"),
                &serde_json::json!({}),
            );
        }
        compare_offer(
            &notes.opened,
            &notes.root,
            item,
            "pin",
            expected,
            &mut failures,
        );
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn notes_made_from_another_apps_task() {
    use serde_json::json;
    let port = Rc::new(LocalPort::in_memory());
    let open = |app: &str| {
        let mut opened = Opened::open(
            ResourceStore::new(port.clone()),
            &built_in(app).unwrap().unwrap(),
            member(tilo_actions::MemberId::person(PERSON)),
            None,
        )
        .unwrap();
        let root = resource_id(app, &opened.open_root().unwrap().id_string());
        Tasks { opened, root }
    };
    let mut tasks = open(APP);
    let mut notes = open("so.tilo.notes");
    let mut pairs = Vec::new();
    for title in ["Pier", "Harbour"] {
        let task = tasks.new_task(title);
        let made = notes.invoke(&ActionAddress::new(notes.root.clone(), "new_note"), &json!({"title":"Brief","body":title,"$from":{"ref":task,"ty":"tl.so.tilo.tasks.Task"}}));
        pairs.push((task, made.resources.first().unwrap().clone()));
    }
    let read = ActionAddress::new(notes.root.clone(), "read");
    for _ in 0..2 {
        for (task, note) in &pairs {
            let saved = notes
                .invoke(&ActionAddress::new(note.clone(), "read"), &json!({}))
                .value
                .unwrap();
            assert_eq!(saved["created"]["from"], json!(task));
            let page = notes
                .invoke(
                    &read,
                    &json!({"field":"notes","where":{"from":task},"limit":10}),
                )
                .value
                .unwrap();
            assert_eq!(page["fields"]["notes"]["count"], 1);
            assert_eq!(page["fields"]["notes"]["items"][0]["item"], json!(note));
        }
        notes = open("so.tilo.notes");
    }

    let rejected = |notes: &mut Tasks, source: &str| {
        let args = json!({"field":"notes","where":{"from": source}});
        let error = notes
            .opened
            .invoke_published(
                &ActionAddress::new(notes.root.clone(), "read"),
                args.as_object().unwrap(),
                &ActionInvoker::person(PERSON),
                &ActionContext::default(),
            )
            .unwrap_err();
        assert!(format!("{error:?}").contains("no resource"), "{error:?}");
    };
    let (task, note) = &pairs[0];
    rejected(&mut notes, &task.replace(APP, "so.tilo.notes"));
    rejected(&mut notes, &format!("{task}-absent"));
    rejected(&mut notes, task.strip_prefix("tl:so.tilo.tasks:").unwrap());
    let mut elsewhere = Opened::open(
        ResourceStore::new(Rc::new(LocalPort::in_memory())),
        &built_in("so.tilo.notes").unwrap().unwrap(),
        member(tilo_actions::MemberId::person(PERSON)),
        None,
    )
    .unwrap();
    let root = resource_id("so.tilo.notes", &elsewhere.open_root().unwrap().id_string());
    rejected(
        &mut Tasks {
            opened: elsewhere,
            root,
        },
        task,
    );
    tasks.invoke(&ActionAddress::new(task.clone(), "remove"), &json!({}));
    notes = open("so.tilo.notes");
    rejected(&mut notes, task);
    let saved = notes
        .invoke(&ActionAddress::new(note.clone(), "read"), &json!({}))
        .value
        .unwrap();
    assert!(saved["created"].get("from").is_none());
}

#[test]
fn task_summary_opens_the_addressed_item_in_a_window() {
    use tilo_resource::Effect as _;
    use tilolang_tilo::publish::Publications;

    let mut tasks = Tasks::founded();
    let item = tasks.new_task("Count samples");
    let other = tasks.new_task("Count samples");
    let host = &tasks.opened.host;
    let planner = tasks.opened.planner(None);
    let tree = Publications::new(host)
        .addressed(host, &planner, &item)
        .unwrap();
    let encode = |resource: &str, action: &str| {
        tilo_actions::api::encode_json(
            std::slice::from_ref(tree.as_ref()),
            &ActionAddress::new(resource, action),
            &serde_json::Map::new(),
        )
    };
    let encoded = encode(&item, "open-task_summary").unwrap();
    assert_eq!(encoded.type_id, tilolang_tilo::effects::OPEN_OPERATION);
    let open = tilolang_tilo::OpenEffect::from_payload(&encoded.payload).unwrap();
    let plan = host.open_plan(APP, open.anchor(), open.view()).unwrap();
    assert_eq!(plan.app, APP);
    assert_eq!(resource_id(APP, &plan.target.unwrap().id_string()), item);
    assert_ne!(item, other);
    let packages = host.packages();
    let meta = &packages.iter().find(|p| p.meta.app == APP).unwrap().meta;
    let task = meta.type_named("Task").unwrap();
    assert_eq!(plan.view.as_deref(), meta.row_view(&task.id));
    assert!(plan.view.is_some());
    assert!(encode(&tasks.root, "open-task_summary").is_err());
    assert!(encode(&item, "open-missing").is_err());
}
