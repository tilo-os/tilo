//! A task is named by its number: the type says `identity number`, the system's index keeps it as
//! `#12` and `12`, and either finds task 12 first and opens that task. The number is a fact of the
//! workspace it was given in: a workspace the person may not read answers none of its numbers.

use std::sync::Arc;

use tilo_desktop_search::indexed::IndexedContent;
use tilo_desktop_search::model::{OPEN_ANCHOR, Source as _, Target};
use tilo_resource::search_index::{
    IndexAction, IndexDelta, IndexEntry, IndexState, IndexWeight, Publisher,
};
use tilo_workspace_search::{AppContentIndex, IndexSearch, deciding};
use tilolang_runtime::Value;
use tilolang_runtime::value::ResourceRef;

use crate::fixtures::Replica;
use crate::tasks::{APP, call, create, workspace};

/// The workspace the person is in.
const MINE: &str = "ada";
/// Another workspace on the same device, which the person may not read.
const OTHER: &str = "someone-else";

/// Twelve task titles, none of them holding a digit: only the number names the twelfth.
const TITLES: [&str; 12] = [
    "Buy oat milk",
    "Take the bins out",
    "Book the dentist",
    "Write the launch post",
    "Outline the draft",
    "Order more coffee",
    "Fix the hallway light",
    "Call the plumber",
    "Plan the offsite",
    "Review the budget",
    "Water the plants",
    "Send the invoice",
];

/// A workspace of twelve tasks: the twelfth is named `#12`.
fn numbered() -> (Replica, Value) {
    let (ada, root) = workspace();
    let mut twelfth = root.clone();
    for title in TITLES {
        twelfth = call(&ada, "new_task", create(&root, title));
    }
    ada.commit();
    (ada, twelfth)
}

/// What the app publishes of its tasks.
fn entries(replica: &Replica) -> Vec<IndexEntry> {
    tilolang_tilo::search::whole(&replica.host)
}

/// The device's index holding `entries` as the app published them in every workspace named.
fn index(entries: Vec<IndexEntry>, workspaces: &[&str]) -> Arc<AppContentIndex> {
    let index = AppContentIndex::in_memory();
    let published = tilolang_tilo::search::publish_whole(
        Publisher::default(),
        IndexState {
            generation: 1,
            secrets_unlocked: None,
        },
        entries,
    );
    for workspace in workspaces {
        for delta in &published.deltas {
            index
                .publish(workspace, APP, "tasks", delta)
                .expect("the index takes what the app publishes");
        }
    }
    Arc::new(index)
}

/// Searching the device's index as the person of the workspace `readable` searches it: the
/// entries of every other workspace are the records they may not read.
fn search(
    index: Arc<AppContentIndex>,
    needle: &str,
    readable: &'static str,
) -> Vec<tilo_desktop_search::Hit> {
    let search = IndexSearch::new(index, deciding(move |_, key| key.workspace == readable));
    IndexedContent::new(
        Arc::new(search),
        tilo_actions::remote::Caller::local_person("ada"),
        str::to_owned,
        "ada",
        Arc::new(|| {}),
    )
    .query(needle)
}

/// The id a hit names, without the prefix the published resource id carries.
fn named_id(anchor: &str) -> &str {
    anchor
        .strip_prefix("tl:")
        .and_then(|rest| rest.split_once(':'))
        .map_or(anchor, |(_, id)| id)
}

/// The single hit `needle` finds, and the task it names, opened.
fn the_task(needle: &str, ada: &Replica, twelfth: &Value) {
    let hits = search(index(entries(ada), &[MINE]), needle, MINE);
    let hit = hits
        .first()
        .unwrap_or_else(|| panic!("{needle} finds the task: {hits:#?}"));
    assert_eq!(
        hit.title, TITLES[11],
        "{needle} finds the task by its number, above every task's words: {hits:#?}"
    );
    let Target::Invoke(chosen) = &hit.target else {
        panic!("the hit opens the app: {:?}", hit.target);
    };
    assert_eq!(chosen.address.action, "open");
    let anchor = chosen
        .arguments
        .get(OPEN_ANCHOR.name.as_ref())
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("the hit names the task: {chosen:?}"));
    let Value::Ref(wanted) = twelfth else {
        panic!("a task: {twelfth:?}");
    };
    let plan = ada
        .host
        .open_plan(APP, named_id(anchor), None)
        .expect("the hit names a task of the workspace");
    assert_eq!(
        plan.target.as_ref().map(ResourceRef::id_string),
        Some(wanted.target.id_string()),
        "{needle} opens the task it found"
    );
}

/// The task's own entry names it by `#12` and by `12`, both as identities the index ranks above
/// the task's words.
#[test]
fn a_task_is_kept_by_its_number_as_an_identity() {
    let (ada, twelfth) = numbered();
    assert_eq!(
        crate::tasks::read(&ada, &twelfth, "number"),
        Value::Int(12),
        "the twelfth task is #12"
    );
    let entries = entries(&ada);
    let entry = entries
        .iter()
        .find(|entry| entry.title == TITLES[11])
        .unwrap_or_else(|| panic!("the twelfth task's entry: {entries:#?}"));
    let identities: Vec<&str> = entry
        .fields
        .iter()
        .filter(|(_, weight)| *weight == IndexWeight::Identity)
        .map(|(text, _)| text.as_str())
        .collect();
    assert_eq!(
        identities,
        ["#12", "12"],
        "the number is kept as a person types it and bare"
    );
    assert!(
        entries
            .iter()
            .filter(|entry| entry.title != TITLES[11])
            .all(|entry| !entry
                .fields
                .iter()
                .any(|(text, weight)| *weight == IndexWeight::Identity
                    && (text == "12" || text == "#12"))),
        "no other task is #12"
    );
}

tilo_test_env::scenario! {
    /// A task is found and opened by its number.
    fn a_number_finds_and_opens_its_task;

    phase the_number_finds_the_task_first_with_or_without_the_hash;
    {
        let (ada, twelfth) = numbered();
        the_task("#12", &ada, &twelfth);
        the_task("12", &ada, &twelfth);
    }

    phase another_workspaces_number_is_not_found;
    {
        let (ada, _twelfth) = numbered();
        // The same `#12`, in a workspace the person may not read.
        let theirs = IndexEntry {
            key: "tl:so.tilo.tasks:their-tasks/task-12".to_owned(),
            resource: "tl:so.tilo.tasks:their-tasks/task-12".to_owned(),
            action: Some(IndexAction {
                resource: "tl:so.tilo.tasks:their-tasks".to_owned(),
                action: "open".to_owned(),
                ..IndexAction::default()
            }),
            title: "Their invoice".to_owned(),
            fields: vec![
                ("12".to_owned(), IndexWeight::Identity),
                ("#12".to_owned(), IndexWeight::Identity),
            ],
            ..IndexEntry::default()
        };
        let index = index(entries(&ada), &[MINE, OTHER]);
        index
            .publish(
                OTHER,
                APP,
                "their-tasks",
                &IndexDelta {
                    upsert: vec![theirs],
                    ..IndexDelta::default()
                }
                .encode()
                .expect("a delta"),
            )
            .expect("the index takes the other workspace's task");
        // Read as the person of this workspace, the other workspace's number is no answer.
        let mine = search(Arc::clone(&index), "#12", MINE);
        assert!(
            mine.iter().any(|hit| hit.title == TITLES[11]),
            "the person's own #12 is found: {mine:#?}"
        );
        assert!(
            mine.iter().all(|hit| hit.title != "Their invoice"),
            "the other workspace's #12 is not found: {mine:#?}"
        );
        // Read as someone of the other workspace, its task is the one its number names.
        let theirs = search(Arc::clone(&index), "#12", OTHER);
        assert!(
            theirs.iter().any(|hit| hit.title == "Their invoice"),
            "each workspace keeps its own #12: {theirs:#?}"
        );
    }
}

#[test]
fn a_document_publishes_each_resource_under_its_declaring_app() {
    use tilolang_tilo::naming::resource_id;
    use tilolang_tilo::search::entries_in;

    let (ada, root) = workspace();
    let task = call(&ada, "new_task", create(&root, "Collect patterns"));
    let note = call(&ada, "write_note", vec![task.clone()]);
    let contacts = "so.tilo.contacts";
    let directory = ada.host.root_of(contacts).unwrap();
    let contact = ada.call(
        contacts,
        "new_contact",
        vec![Value::resource(&directory), Value::text("Taylor Weaver")],
    );
    ada.commit();
    let documents = ada.doc.documents();
    let targets = [(APP, task), ("so.tilo.notes", note), (contacts, contact)].map(|(app, made)| {
        let Value::Ref(item) = made else {
            panic!("expected a created resource")
        };
        (app, resource_id(app, &item.target.id_string()))
    });
    for (publisher, _) in &targets {
        let rows: Vec<_> = documents
            .iter()
            .flat_map(|doc| entries_in(&ada.host, publisher, doc).unwrap())
            .collect();
        for (owner, id) in &targets {
            assert_eq!(
                rows.iter().filter(|row| row.resource == *id).count(),
                usize::from(owner == publisher),
                "only the declaring app publishes the resource"
            );
        }
    }
}

#[derive(Clone, Copy)]
enum Body {
    Present,
    Absent,
    Interrupted,
}

#[test]
fn an_unavailable_body_cannot_publish_a_partial_note() {
    use collab_types::store::wire::{Command, Reply};
    use std::cell::Cell;
    use std::rc::Rc;
    use tilo_resource_store::Port;
    use tilolang_runtime::Actor;
    use tilolang_tilo::host::Host;
    use tilolang_tilo::resources::ResourceStore;
    use tilolang_tilo::runtime::ids::MemberId;
    use tilolang_tilo::search::entries_in;
    struct Reading {
        inner: Rc<dyn Port>,
        body: Body,
        asked: Cell<bool>,
    }
    impl Port for Reading {
        fn command(&self, command: Command) -> Result<Reply, String> {
            if matches!(&command,Command::Content{kind,..}|Command::ObserveRich{kind,..} if kind == "tl.so.tilo.notes.Note")
            {
                self.asked.set(true);
                match self.body {
                    Body::Interrupted => return Err("reading interrupted".into()),
                    Body::Absent => {
                        return Ok(match command {
                            Command::ObserveRich { .. } => Reply::ObservedRich {
                                content: None,
                                heads: Vec::new(),
                            },
                            _ => Reply::Content(None),
                        });
                    }
                    Body::Present => {}
                }
            }
            self.inner.command(command)
        }
        crate::delegate_port_methods!(*inner);
    }
    let (ada, _) = workspace();
    let app = "so.tilo.notes";
    let root = ada.host.root_of(app).unwrap();
    let note = ada.call(
        app,
        "new_note",
        vec![
            Value::resource(&root),
            Value::text("Workshop"),
            Value::text("Blue thread"),
        ],
    );
    ada.commit();
    let doc = ada
        .doc
        .documents()
        .into_iter()
        .find(|doc| {
            ada.doc
                .store()
                .port()
                .held(doc)
                .unwrap_or_default()
                .iter()
                .any(|(kind, _)| kind == "tl.so.tilo.notes.Note")
        })
        .unwrap();
    let publish = |body| {
        let port = Rc::new(Reading {
            inner: ada.doc.store().port(),
            body,
            asked: Cell::new(false),
        });
        let host = Host::open(
            ResourceStore::new(port.clone()),
            Actor::from(MemberId::person("ada")),
            None,
            || None,
        )
        .unwrap();
        crate::fixtures::load_packages(&host, crate::tasks::PACKAGES);
        let result = entries_in(&host, app, &doc);
        assert!(port.asked.get());
        result
    };
    let absent = publish(Body::Absent).unwrap();
    assert!(absent.iter().any(|row| row.title == "Workshop"));
    let first = publish(Body::Interrupted);
    let initial = publish(Body::Present).unwrap();
    assert!(
        initial.iter().any(|row| row.title == "Workshop"
            && row.fields.iter().any(|(s, _)| s.contains("Blue thread")))
    );
    ada.call(app, "add_text", vec![note, Value::text("Green thread")]);
    ada.commit();
    let update = publish(Body::Interrupted);
    let recovered = publish(Body::Present).unwrap();
    assert!(recovered.iter().any(|row| row.title == "Green thread"));
    assert!(
        first.is_err() && update.is_err(),
        "incomplete initial or replacement slot"
    );
}

#[test]
fn a_withdrawn_reading_cannot_publish_an_empty_document() {
    use std::cell::Cell;
    use std::rc::Rc;

    use collab_types::store::wire::{Command, Reply};
    use tilo_resource_store::{LocalPort, Port};
    use tilolang_runtime::Actor;
    use tilolang_tilo::host::Host;
    use tilolang_tilo::resources::ResourceStore;
    use tilolang_tilo::runtime::ids::MemberId;
    use tilolang_tilo::search::entries_in;

    struct Reading(LocalPort, Cell<bool>);
    impl Port for Reading {
        fn command(&self, command: Command) -> Result<Reply, String> {
            self.0.command(command)
        }

        fn held(&self, document: &str) -> Option<Vec<(String, String)>> {
            self.1.get().then(|| self.0.held(document))?
        }
    }

    let reading = Rc::new(Reading(LocalPort::in_memory(), Cell::new(true)));
    let store = ResourceStore::new(reading.clone());
    let host = Host::open(store, Actor::from(MemberId::person("ada")), None, || None).unwrap();
    let publish = || entries_in(&host, APP, "*/root-list#0");
    let empty = publish();
    reading.1.set(false);
    let unavailable = publish();
    reading.1.set(true);
    assert_eq!(publish(), empty);
    assert_eq!(empty, Ok(Vec::new()));
    assert!(unavailable.is_err());
}
