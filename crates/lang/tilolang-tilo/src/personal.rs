//! A person's own state of an app's workspace: the view state they set in views, and what they
//! have seen.
//!
//! The runtime holds those slots while a window is open ([`tilolang_runtime::view_state`]); the
//! store keeps them, so what a person picked is still theirs after a restart and reaches their
//! other devices. Each person's state of one app is one resource of the kind [`KIND`] in the
//! device's resource store ([`id_of`]), which only that person reads: its kind's readers are its
//! author ([`crate::surface::personal_surface`]), so the store places it in a document of theirs
//! alone and it reaches only their devices. The app's own process writes it as itself, for them:
//! the change names the app as its invoker and the person it acted for, which is the attribution
//! an app's own action makes for the member whose session it runs in.
//!
//! The resource indexes nothing; its content holds the state:
//!
//! ```text
//! views  { "[\"<window>\",\"<state>\"]": <value as JSON> }   the view state, per window and slot
//! seen   { "<resource>": { change, at } }                    the newest version they saw
//! runs   { "<run>": true }                                    the runs they reviewed
//! ```
//!
//! Every write keeps one slot or one mark, as an edit of that one entry, so two devices of the
//! person that keep different entries at once both keep theirs.

use collab_types::store::Resource;
use collab_types::store::wire::{Command, Edit, Reply};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use tilo_resource_store::Stamp;
use tilolang_runtime::ids::{Actor, MemberId};
use tilolang_runtime::seen::SeenMark;
use tilolang_runtime::value::Value;
use tilolang_runtime::view_state::StateKey;

use tilo_resource_store::Port;

/// The kind each person's own state of an app is kept as.
pub const KIND: &str = tilolang::PERSONAL_RESOURCE_TYPE;

/// The app that keeps the state: the tilolang host's own, since the state is of the windows it
/// runs rather than of one package's types.
pub const OWNER: &str = tilolang::HOST_APP;

/// The verb keeping one slot of view state.
pub const VIEW_STATE: &str = "view-state";
/// The verb keeping one seen mark.
pub const SEEN: &str = "seen";
/// The verb keeping the runs a person reviewed.
pub const RUNS: &str = "seen-runs";

/// The content map of the view state, by window and slot.
const VIEWS: &str = "views";
/// The content map of the seen marks, by resource.
const SEEN_MARKS: &str = "seen";
/// The content map of the reviewed runs.
const REVIEWED: &str = "runs";

/// The id `view`'s state is kept under for the window that takes the shell's tab `tab`: each
/// window of an app is at its own place, so two windows of Tasks stand on two places, and a window
/// keeps its place on the person's other devices and after a restart, where the shell keeps the
/// same tab.
#[must_use]
pub fn in_window(tab: u64, view: &str) -> String {
    format!("{tab}/{view}")
}

/// The view whose state is kept under `kept` for the window of the tab `tab`, as [`in_window`]
/// writes it; `None` for another window's.
#[must_use]
pub fn of_window(tab: u64, kept: &str) -> Option<&str> {
    kept.strip_prefix(&format!("{tab}/"))
}

/// What a window that has no place of its own yet stands on: `view`'s state where the person last
/// set it in any window of the app. Every slot a window keeps is kept here too, so a window opened
/// again after its app quit (a new tab, with nothing kept under it) opens where the person left
/// it, as one the shell put back under its own tab does.
#[must_use]
pub fn last_set(view: &str) -> String {
    format!("{LAST_SET}/{view}")
}

/// The view whose state is kept under `kept` as where the person last set it ([`last_set`]);
/// `None` for a window's own.
#[must_use]
pub fn of_last_set(kept: &str) -> Option<&str> {
    kept.strip_prefix(LAST_SET)?.strip_prefix('/')
}

/// What [`last_set`] keeps its slots under in place of a window's tab.
const LAST_SET: &str = "last";

/// The person `id` as the runtime names them.
#[must_use]
pub fn actor(id: &str) -> Actor {
    Actor::Member(MemberId::person(id))
}

/// The person `who` is, when they are one: whose own state is kept.
#[must_use]
pub fn person_of(who: &Actor) -> Option<&str> {
    who.member_id()?.person_id()
}

/// What a store is told of the kind: its author alone reads it. Only that, so the store checks
/// no change's verb against this one surface.
#[must_use]
pub fn readers() -> tilo_resource_store::Schema {
    tilo_resource_store::Schema {
        readers: std::iter::once((
            KIND.to_owned(),
            tilo_actions::surface::ReaderRule::Author {
                until: None,
                here: false,
            },
        ))
        .collect(),
        ..tilo_resource_store::Schema::default()
    }
}

/// The id of `person`'s own state of the app `app` in the store.
#[must_use]
pub fn id_of(app: &str, person: &str) -> String {
    format!("{app}@{}", person.to_ascii_lowercase())
}

/// One slot of the person's view state, as the runtime keys it and as the store keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    /// Whose state it is.
    pub person: String,
    /// The id of the view that declared the state, in the window it is kept for ([`in_window`]).
    pub window: String,
    /// The declaration's id.
    pub state: String,
    /// What the person set it to.
    pub value: Value,
}

impl Slot {
    /// The runtime's key for the slot.
    #[must_use]
    pub fn key(&self) -> StateKey {
        StateKey::view(self.window.clone(), actor(&self.person), self.state.clone())
    }
}

/// The newest version of a resource one person has seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// Whose mark it is.
    pub person: String,
    /// The resource, as [`tilolang_runtime::value::ResourceRef::id_string`] writes it.
    pub resource: String,
    /// The version they saw, and when.
    pub mark: SeenMark,
}

/// One run a person reviewed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reviewed {
    /// Whose review it is.
    pub person: String,
    /// The run's id.
    pub run: String,
}

/// A person's own state of an app: the window state they set, what they have seen, and the runs
/// they reviewed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PersonalState {
    /// How their windows show their resources, and where they are in them.
    pub slots: Vec<Slot>,
    /// Per resource, the newest version they saw.
    pub seen: Vec<Seen>,
    /// The runs they reviewed.
    pub runs: Vec<Reviewed>,
}

impl PersonalState {
    /// Everything `person` holds here, and nothing of anyone else's.
    #[must_use]
    pub fn of(&self, person: &str) -> Self {
        let theirs = |who: &str| who.eq_ignore_ascii_case(person);
        Self {
            slots: self
                .slots
                .iter()
                .filter(|slot| theirs(&slot.person))
                .cloned()
                .collect(),
            seen: self
                .seen
                .iter()
                .filter(|seen| theirs(&seen.person))
                .cloned()
                .collect(),
            runs: self
                .runs
                .iter()
                .filter(|reviewed| theirs(&reviewed.person))
                .cloned()
                .collect(),
        }
    }

    /// Whether nothing is set or seen here yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty() && self.seen.is_empty() && self.runs.is_empty()
    }
}

/// One piece of a person's own state, as a write keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "keep", rename_all = "kebab-case")]
pub enum Keep {
    /// `state` of the window `window` (`StateKey::view`'s id) is `value`: [`Value`]'s JSON
    /// form, kept as `person`'s.
    View {
        person: String,
        window: String,
        state: String,
        value: Json,
    },
    /// `person` has seen `resource` up to `mark`; `None` takes the mark back.
    Seen {
        person: String,
        resource: String,
        mark: Option<SeenMark>,
    },
    /// The runs `person` reviewed, all of them: the ones kept before and not named are dropped.
    Runs { person: String, runs: Vec<String> },
    /// `state` of the window `window` is deleted from the record's state: a secret the person
    /// typed, which a record kept from before it was never to keep. The record's history still
    /// holds the old value until the record is rotated; a delete is a change like any other.
    Forget {
        person: String,
        window: String,
        state: String,
    },
}

impl Keep {
    /// The verb the write is stamped with.
    #[must_use]
    pub fn verb(&self) -> &'static str {
        match self {
            Self::View { .. } | Self::Forget { .. } => VIEW_STATE,
            Self::Seen { .. } => SEEN,
            Self::Runs { .. } => RUNS,
        }
    }

    /// Whose state the write keeps.
    #[must_use]
    pub fn person(&self) -> &str {
        match self {
            Self::View { person, .. }
            | Self::Seen { person, .. }
            | Self::Runs { person, .. }
            | Self::Forget { person, .. } => person,
        }
    }

    /// The write keeping the slot `key` set on this device.
    ///
    /// # Errors
    /// The slot is nobody's, or its value is not one the runtime keeps as JSON.
    pub fn view(key: &StateKey, value: &Value) -> Result<Self, String> {
        if !key.declared {
            return Err(
                "a reading the runtime keeps for the platform is nobody's state".to_owned(),
            );
        }
        let person = key
            .actor
            .as_ref()
            .and_then(person_of)
            .ok_or_else(|| "a reading no person set is not a person's state".to_owned())?
            .to_owned();
        let value = tilolang_runtime::value::to_json(value)?;
        Ok(Self::View {
            person,
            window: key.window.clone(),
            state: key.state.clone(),
            value,
        })
    }

    /// The edits of the content that keep this, given what the content holds now.
    fn edits(&self, content: &Map<String, Json>) -> Vec<Edit> {
        match self {
            Self::View {
                window,
                state,
                value,
                ..
            } => vec![Edit::MapPut {
                field: VIEWS.to_owned(),
                key: view_key(window, state),
                value: value.clone(),
            }],
            Self::Seen {
                resource,
                mark: Some(mark),
                ..
            } => vec![Edit::MapPut {
                field: SEEN_MARKS.to_owned(),
                key: resource.clone(),
                value: serde_json::json!({ "change": mark.change, "at": mark.at }),
            }],
            Self::Seen {
                resource,
                mark: None,
                ..
            } => vec![Edit::MapDelete {
                field: SEEN_MARKS.to_owned(),
                key: resource.clone(),
            }],
            Self::Forget { window, state, .. } => vec![Edit::MapDelete {
                field: VIEWS.to_owned(),
                key: view_key(window, state),
            }],
            Self::Runs { runs, .. } => {
                let held = content.get(REVIEWED).and_then(Json::as_object);
                let dropped = held
                    .into_iter()
                    .flat_map(Map::keys)
                    .filter(|run| !runs.contains(run))
                    .map(|run| Edit::MapDelete {
                        field: REVIEWED.to_owned(),
                        key: run.clone(),
                    });
                let kept = runs
                    .iter()
                    .filter(|run| !held.is_some_and(|held| held.contains_key(*run)))
                    .map(|run| Edit::MapPut {
                        field: REVIEWED.to_owned(),
                        key: run.clone(),
                        value: Json::Bool(true),
                    });
                dropped.chain(kept).collect()
            }
        }
    }
}

/// The key a slot is kept under in the view map: the window and the slot, as a JSON pair, so
/// neither needs a separator it could itself hold.
fn view_key(window: &str, state: &str) -> String {
    serde_json::to_string(&(window, state)).unwrap_or_default()
}

/// What `person` keeps of the app `app`, as the store holds it now: nothing when they kept
/// nothing yet.
///
/// # Errors
/// When the store cannot be read.
pub fn read(port: &dyn Port, app: &str, person: &str) -> Result<PersonalState, String> {
    Ok(state_of(
        person,
        &content(port, app, person)?.unwrap_or_default(),
    ))
}

/// What the person's state of `app` keeps of the resource `address`'s declared `state`, as the
/// JSON the window wrote it.
///
/// # Errors
/// When the store cannot be read.
pub fn shown_json(
    port: &dyn Port,
    app: &str,
    person: &str,
    address: &str,
    state: &str,
) -> Result<Option<Json>, String> {
    let content = content(port, app, person)?.unwrap_or_default();
    let key = view_key(&tilolang_runtime::view_state::shown_window(address), state);
    Ok(content
        .get(VIEWS)
        .and_then(Json::as_object)
        .and_then(|views| views.get(&key))
        .cloned())
}

/// Keep `keeps`, the changes `person` made of their own state of the app `app`, in the store as
/// the app's writes for them: their resource is made the first time, readable by them alone, and
/// each change is its own write. A change of anyone else's state is refused, and keeps nothing.
///
/// # Errors
/// A change is someone else's, or the store refused it; what came before it is kept.
pub fn keep(port: &dyn Port, app: &str, person: &str, keeps: &[Keep]) -> Result<(), String> {
    if let Some(other) = keeps
        .iter()
        .find(|keep| !keep.person().eq_ignore_ascii_case(person))
    {
        return Err(format!(
            "only a person keeps their own state, not {}'s",
            other.person()
        ));
    }
    let id = id_of(app, person);
    let mut held = content(port, app, person)?;
    for keep in keeps {
        let stamp = stamp(keep.verb(), app, person);
        let none = Map::new();
        let edits = keep.edits(held.as_ref().unwrap_or(&none));
        if edits.is_empty() {
            continue;
        }
        let edit = Command::Edit {
            kind: KIND.to_owned(),
            id: id.clone(),
            edits: edits.clone(),
            stamp: stamp.clone(),
        };
        let command = if held.is_some() {
            edit
        } else {
            let made = Command::Put {
                kind: KIND.to_owned(),
                id: id.clone(),
                // Its readers are its author's alone, as its kind says.
                resource: Resource::default(),
                stamp,
            };
            Command::Batch(vec![made, edit])
        };
        port.command(command)?;
        let content = held.get_or_insert_with(Map::new);
        for edit in &edits {
            apply(content, edit);
        }
    }
    Ok(())
}

/// The content of `person`'s state of `app`: `None` while the store holds no resource of it.
/// What `person`'s state of `app` keeps, or `None` when the store keeps none: one read, since the
/// content itself says whether the state is there. Asking for the resource first cost a second
/// round trip on the path that opens every window.
fn content(port: &dyn Port, app: &str, person: &str) -> Result<Option<Map<String, Json>>, String> {
    let id = id_of(app, person);
    match port.command(Command::Content {
        kind: KIND.to_owned(),
        id,
    })? {
        Reply::Content(None) => Ok(None),
        Reply::Content(Some(Json::Object(content))) => Ok(Some(content)),
        Reply::Content(Some(_)) => Ok(Some(Map::new())),
        other => Err(format!("a read answered {other:?}")),
    }
}

/// `content` as `edit` leaves it: what the next change of the same keep is decided against.
fn apply(content: &mut Map<String, Json>, edit: &Edit) {
    match edit {
        Edit::MapPut { field, key, value } => {
            let map = content
                .entry(field.clone())
                .or_insert_with(|| Json::Object(Map::new()));
            if !map.is_object() {
                *map = Json::Object(Map::new());
            }
            if let Some(map) = map.as_object_mut() {
                map.insert(key.clone(), value.clone());
            }
        }
        Edit::MapDelete { field, key } => {
            if let Some(map) = content.get_mut(field).and_then(Json::as_object_mut) {
                map.remove(key);
            }
        }
        Edit::Set { .. }
        | Edit::Splice { .. }
        | Edit::Add { .. }
        | Edit::Remove { .. }
        | Edit::Merge { .. } => {}
    }
}

/// The stamp of one write of `person`'s own state of `app`, of the verb `verb`: the app's own
/// write for them, the app its invoker and the person the one it acts for. A record of a kind
/// only its author reads is the person's to read, and its change says the app wrote it for them.
fn stamp(verb: &str, app: &str, person: &str) -> Stamp {
    let wrote = tilo_actions::Acting::by_app(app).acting_for(tilo_actions::Acting::person(person));
    Stamp {
        invoked: String::new(),
        verb: verb.to_owned(),
        invoker: Stamp::by(&wrote.by),
        acted_for: Some(person.to_owned()),
        invocation: uuid::Uuid::new_v4().to_string(),
        at: crate::clock::system_time(),
        ..Stamp::default()
    }
}

/// What `content`, `person`'s state, holds.
fn state_of(person: &str, content: &Map<String, Json>) -> PersonalState {
    let map = |field: &str| content.get(field).and_then(Json::as_object);
    let slots = map(VIEWS)
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let (window, state) = serde_json::from_str::<(String, String)>(key)
                .inspect_err(|error| tracing::warn!(%error, "personal: a slot's key does not read"))
                .ok()?;
            // A slot the host keeps as document JSON — a window's find, which the shell and the
            // app read as the document it is — is no value the runtime encodes. It is read back
            // as that document, so a person's state loses nothing and the warning below is for
            // what neither is.
            let kept = value;
            let value = tilolang_runtime::value::from_json(kept).or_else(|error| match kept {
                Json::Object(_) => Ok(Value::Json(Box::new(kept.clone()))),
                _ => Err(error),
            });
            let value = value
                .inspect_err(|error| {
                    // The slot and the shape of what it holds, never the value: a state can be
                    // a person's own words.
                    let keys: Vec<&str> = kept
                        .as_object()
                        .into_iter()
                        .flat_map(|object| object.keys().map(String::as_str))
                        .collect();
                    tracing::warn!(
                        ?error,
                        %window,
                        %state,
                        ?keys,
                        "personal: a kept value is not one the runtime holds"
                    );
                })
                .ok()?;
            Some(Slot {
                person: person.to_owned(),
                window,
                state,
                value,
            })
        })
        .collect();
    let seen = map(SEEN_MARKS)
        .into_iter()
        .flatten()
        .filter_map(|(resource, mark)| {
            let text = |name: &str| mark.get(name).and_then(Json::as_str).map(str::to_owned);
            Some(Seen {
                person: person.to_owned(),
                resource: resource.clone(),
                mark: SeenMark {
                    change: text("change")?,
                    at: text("at").unwrap_or_default(),
                },
            })
        })
        .collect();
    let runs = map(REVIEWED)
        .into_iter()
        .flatten()
        .map(|(run, _)| Reviewed {
            person: person.to_owned(),
            run: run.clone(),
        })
        .collect();
    PersonalState { slots, seen, runs }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_resource_store::LocalPort;

    const APP: &str = "so.tilo.lang.tasks";

    /// One store, as the person `reader` reads it: only resources whose readers are them.
    struct As {
        store: std::rc::Rc<std::cell::RefCell<tilo_resource_store::Store>>,
        reader: &'static str,
    }

    impl Port for As {
        fn command(&self, command: Command) -> Result<Reply, String> {
            if command.writes() {
                return tilo_resource_store::wire::write(&mut self.store.borrow_mut(), command)
                    .map(|_| Reply::Written)
                    .map_err(|refused| refused.to_string());
            }
            tilo_resource_store::wire::read(&self.store.borrow(), &command, &|readers| {
                readers == "*" || readers == self.reader
            })
            .ok_or_else(|| "no read".to_owned())
        }
    }

    fn view(person: &str, window: &str, state: &str, value: Json) -> Keep {
        Keep::View {
            person: person.to_owned(),
            window: window.to_owned(),
            state: state.to_owned(),
            value,
        }
    }

    fn seen(person: &str, resource: &str, mark: Option<SeenMark>) -> Keep {
        Keep::Seen {
            person: person.to_owned(),
            resource: resource.to_owned(),
            mark,
        }
    }

    fn mark(change: &str) -> SeenMark {
        SeenMark {
            change: change.repeat(32),
            at: "2026-11-04T12:00:00Z".to_owned(),
        }
    }

    /// A store with the personal kind's rule declared, keeping every command it is sent: what a
    /// write of a person's state names, and what the store makes of it.
    struct Recorded {
        store: LocalPort,
        commands: std::cell::RefCell<Vec<Command>>,
    }

    impl Recorded {
        fn new() -> Self {
            let store = LocalPort::in_memory();
            Port::declare(&store, readers());
            Self {
                store,
                commands: std::cell::RefCell::default(),
            }
        }
    }

    impl Port for Recorded {
        fn command(&self, command: Command) -> Result<Reply, String> {
            self.commands.borrow_mut().push(command.clone());
            self.store.command(command)
        }

        fn declare(&self, schema: tilo_resource_store::Schema) {
            self.store.declare(schema);
        }
    }

    /// The app's own write of a person's state reads back as theirs, and says the app wrote it
    /// for them: the app is the invoker, the person the one it acted for.
    #[test]
    fn a_persons_state_is_the_apps_write_for_them_and_reads_back() {
        let port = Recorded::new();
        keep(
            &port,
            APP,
            "ada",
            &[view("ada", "1/tasks", "place", Json::from("today"))],
        )
        .expect("the app keeps the person's state");
        let theirs = read(&port, APP, "ada").expect("their state reads");
        assert_eq!(theirs.slots.len(), 1);
        assert_eq!(theirs.slots[0].value, Value::text("today"));

        let commands = port.commands.borrow();
        let written = commands
            .iter()
            .find_map(|command| match command {
                Command::Batch(written) => Some(written),
                _ => None,
            })
            .unwrap_or_else(|| {
                panic!("a write makes the record and keeps the place, none among {commands:?}")
            });
        for command in written {
            let stamp = match command {
                Command::Put { stamp, .. } | Command::Edit { stamp, .. } => stamp,
                other => panic!("the write is a put and an edit, not {other:?}"),
            };
            assert_eq!(
                stamp.invoked_by(),
                Some(Actor::App(APP.into())),
                "the app wrote it"
            );
            assert_eq!(
                stamp.acted_for.as_deref(),
                Some("ada"),
                "for the person whose state it is"
            );
        }
    }

    /// A slot the host keeps as document JSON — a window's find, written as the document it is
    /// and read raw by the shell and the app — is read back as that document: a person's state
    /// loses no slot, and the warning is for what neither an encoded value nor a document is.
    #[test]
    fn a_slot_the_host_keeps_as_json_reads_back_as_that_json() {
        let port = Recorded::new();
        let found = serde_json::json!({"query": "x"});
        keep(
            &port,
            APP,
            "ada",
            &[
                view(
                    "ada",
                    &tilolang_runtime::view_state::shown_window("so.tilo.notes/notes/n1"),
                    "find",
                    found.clone(),
                ),
                view("ada", "1/tasks", "place", Json::from("today")),
            ],
        )
        .expect("the app keeps the person's state");
        let theirs = read(&port, APP, "ada").expect("their state reads");
        assert_eq!(theirs.slots.len(), 2, "no slot is lost");
        assert!(
            theirs
                .slots
                .iter()
                .any(|slot| slot.state == "find"
                    && slot.value == Value::Json(Box::new(found.clone()))),
            "the find is the document it was kept as: {:?}",
            theirs.slots
        );
        assert!(
            theirs
                .slots
                .iter()
                .any(|slot| slot.state == "place" && slot.value == Value::text("today")),
            "the encoded value is the value it was"
        );
    }

    /// Reading the person's state asks the store once, whether or not it keeps any: a second
    /// read for the resource would be a round trip more on the path that opens every window.
    #[test]
    fn a_persons_state_is_read_in_one_round_trip() {
        let port = Recorded::new();
        for person in ["ada", "bo"] {
            port.commands.borrow_mut().clear();
            let _ = read(&port, APP, person).expect("their state reads");
            let reads: Vec<Command> = port
                .commands
                .borrow()
                .iter()
                .filter(|command| !command.writes())
                .cloned()
                .collect();
            assert_eq!(
                reads.len(),
                1,
                "{person}'s state is read in one command, not {reads:?}"
            );
            assert!(
                matches!(reads[0], Command::Content { .. }),
                "the content says whether the state is kept: {reads:?}"
            );
        }
    }

    tilo_test_env::scenario! {
        fn kept_state_reads_back_as_it_was_kept;

        phase a_persons_view_state_and_seen_marks_read_back_as_they_were_kept;
        {
            let port = LocalPort::in_memory();
            keep(
                &port,
                APP,
                "ada",
                &[
                    view("ada", "1/tasks", "place", Json::from("today")),
                    view("ada", "1/tasks", "scroll", Json::from(120)),
                    seen("ada", "inbox", Some(mark("ab"))),
                    Keep::Runs {
                        person: "ada".to_owned(),
                        runs: vec!["run-7".to_owned()],
                    },
                ],
            )
            .expect("her state keeps");
            let theirs = read(&port, APP, "ada").expect("her state reads");
            let mut slots: Vec<String> = theirs
                .slots
                .iter()
                .map(|slot| format!("{}={:?}", slot.state, slot.value))
                .collect();
            slots.sort();
            assert_eq!(slots, ["place=Text(\"today\")", "scroll=Int(120)"]);
            assert_eq!(
                theirs.slots[0].key().window,
                "1/tasks",
                "a slot is kept for its window"
            );
            assert_eq!(theirs.seen.len(), 1);
            assert_eq!(theirs.seen[0].resource, "inbox");
            assert_eq!(theirs.seen[0].mark, mark("ab"));
            assert_eq!(theirs.runs[0].run, "run-7");
        }

        phase a_slot_kept_twice_reads_back_once_as_it_is_now;
        {
            let port = LocalPort::in_memory();
            keep(&port, APP, "ada", &[view("ada", "1/tasks", "place", Json::from("inbox"))])
                .expect("kept");
            keep(&port, APP, "ada", &[view("ada", "1/tasks", "place", Json::from("today"))])
                .expect("kept again");
            let theirs = read(&port, APP, "ada").expect("her state reads");
            assert_eq!(theirs.slots.len(), 1);
            assert_eq!(theirs.slots[0].value, Value::text("today"));
        }

        phase nothing_kept_reads_as_nothing;
        {
            let port = LocalPort::in_memory();
            assert!(read(&port, APP, "ada").expect("reads").is_empty());
        }

        phase a_taken_back_mark_is_no_mark_and_reviewed_runs_replace_the_ones_before;
        {
            let port = LocalPort::in_memory();
            keep(
                &port,
                APP,
                "ada",
                &[
                    seen("ada", "inbox", Some(mark("cd"))),
                    seen("ada", "inbox", None),
                    Keep::Runs {
                        person: "ada".to_owned(),
                        runs: vec!["run-1".to_owned(), "run-2".to_owned()],
                    },
                    Keep::Runs {
                        person: "ada".to_owned(),
                        runs: vec!["run-2".to_owned()],
                    },
                ],
            )
            .expect("kept");
            let theirs = read(&port, APP, "ada").expect("reads");
            assert!(theirs.seen.is_empty(), "{theirs:?}");
            assert_eq!(
                theirs.runs,
                vec![Reviewed {
                    person: "ada".to_owned(),
                    run: "run-2".to_owned(),
                }]
            );
        }
    }

    tilo_test_env::scenario! {
        fn a_persons_state_is_theirs_alone;

        phase two_people_and_two_apps_keep_theirs_apart;
        {
            let port = LocalPort::in_memory();
            keep(&port, APP, "ada", &[view("ada", "1/tasks", "place", Json::from("today"))])
                .expect("ada keeps hers");
            keep(&port, APP, "bo", &[view("bo", "1/tasks", "place", Json::from("inbox"))])
                .expect("bo keeps his");
            keep(
                &port,
                "so.tilo.lang.notes",
                "ada",
                &[view("ada", "2/notes", "place", Json::from("all"))],
            )
            .expect("ada keeps her notes' place");
            let hers = read(&port, APP, "ada").expect("reads");
            assert_eq!(hers.slots.len(), 1);
            assert_eq!(hers.slots[0].value, Value::text("today"));
            assert_eq!(read(&port, APP, "bo").expect("reads").slots[0].value, Value::text("inbox"));
            assert!(read(&port, APP, "cy").expect("reads").is_empty());
        }

        phase her_state_is_read_by_her_alone;
        {
            let store = tilo_resource_store::Store::new("workspace");
            let store = std::rc::Rc::new(std::cell::RefCell::new(store));
            store.borrow_mut().declare(readers()).expect("the personal kind's reader rule is declared");
            let hers = As { store: std::rc::Rc::clone(&store), reader: "ada" };
            let his = As { store, reader: "bo" };
            keep(&hers, APP, "AdA", &[view("AdA", "1/tasks", "place", Json::from("today"))])
                .expect("kept");
            assert_eq!(read(&hers, APP, "ada").expect("reads").slots.len(), 1);
            assert!(
                read(&his, APP, "ada").expect("reads").is_empty(),
                "bo reads nothing of hers"
            );
        }

        phase a_change_for_another_person_is_refused_and_keeps_nothing;
        {
            let port = LocalPort::in_memory();
            let error = keep(&port, APP, "bo", &[view("ada", "1/tasks", "place", Json::from("x"))])
                .expect_err("bo keeps no state of ada's");
            assert!(error.contains("their own state"), "{error}");
            assert!(read(&port, APP, "ada").expect("reads").is_empty());
            assert!(read(&port, APP, "bo").expect("reads").is_empty());
        }

        phase a_reading_the_platform_keeps_is_not_the_persons_state;
        {
            let key = StateKey::runtime("tasks", None, "present");
            assert!(Keep::view(&key, &Value::text("ada")).is_err());
        }
    }
}
