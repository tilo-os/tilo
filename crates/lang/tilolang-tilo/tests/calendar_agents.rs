//! A workspace's calendar entries as its members and their agents reach them. An entry is kept by
//! the calendar server, and what it keeps is changed there: putting an entry in, inviting people
//! or deleting one is told to the server for good, so it reaches outside — a person's press asks
//! them for it, and an agent's call asks its person. A field people change (the title, the
//! categories) is set back by undo at the server too, so it is an undoable change: it runs as its
//! caller makes it, by their grants. What an agent may change at all is an entry it put in
//! itself: what its person entered (with another client of theirs, so the entry came from the
//! server) and an invitation that reached the calendar another way are refused to it with why.
//! It files its person's entry, except one its person invites others to, which filing would have
//! the server write to.
//!
//! The person's answer is the dispatch's: a call that asks reaches it ([`Asks`]) and waits there,
//! and once the person allowed it the dispatch delivers it again as approved.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::json;
use tilo_action_policy::{MemberAccess, Role, WorkspacePolicy};
use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_runtime::ids::MemberId;
use tilolang_runtime::origin::OriginWrite;
use tilolang_runtime::{Actor, InvokeOutcome, ResourceRef, RunOutcome, RuntimeError, Value};
use tilolang_tilo::MetaExt as _;
use tilolang_tilo::publish::Caller;

use crate::fixtures::{CALENDAR_SET, Replica, Workspace, target};

const APP: &str = "so.tilo.calendar";
const WORKSPACE: &str = "workspace";
/// The address her calendar account signs in as.
const ADDRESS: &str = "ada@example.test";

/// The calls the dispatch was handed to ask a person about, each left waiting.
#[derive(Clone, Default)]
struct Asks(Rc<RefCell<Vec<Invocation>>>);

impl Invoker for Asks {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        let mut asked = self.0.borrow_mut();
        asked.push(invocation.clone());
        Invoked::Pending(format!("asked-{}", asked.len()))
    }
}

impl Asks {
    fn count(&self) -> usize {
        self.0
            .borrow()
            .iter()
            .filter(|asked| matches!(asked, Invocation::Action { asks: true, .. }))
            .count()
    }

    /// What the last question showed, each as its label and value.
    fn shown(&self) -> Vec<(String, String)> {
        match self.0.borrow().last() {
            Some(Invocation::Action { shows, .. }) => shows
                .iter()
                .map(|shown| (shown.label.clone(), shown.value.clone()))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Ada owns the workspace and Bo edits it. Only `Ada::new` adds her account's Work calendar.
struct Ada {
    replica: Replica,
    asks: Asks,
    root: ResourceRef,
}

fn herself() -> Actor {
    Actor::from(MemberId::person("ada"))
}

/// The agent `person`'s device handed its session to.
fn assistant_of(person: &str) -> Caller {
    Caller {
        actor: MemberId::agent("assistant", person).into(),
        agent: true,
        on_behalf_of: Some(person.to_owned()),
        handed: true,
        app: None,
        holds_connection: false,
        run: None,
        acting: None,
    }
}

impl Ada {
    fn open(doc: Workspace) -> Self {
        let mut policy = WorkspacePolicy::new(WORKSPACE, "ada");
        policy.members.insert("bo".to_owned(), Role::Editor.into());
        let access = MemberAccess::person(policy, "ada");
        let (replica, _) = Replica::access("ada", doc, CALENDAR_SET, Some(access));
        let asks = Asks::default();
        replica.host.runtime().set_foreign_invoker(asks.clone());
        let root = replica.host.root_of(APP).expect("the calendar's root");
        replica.commit();
        Self {
            replica,
            asks,
            root,
        }
    }

    fn new() -> Self {
        let ada = Self::open(Workspace::new());
        ada.origin(vec![OriginWrite::Insert {
            owner: ada.root.clone(),
            field: ada.field("Calendars", "accounts"),
            ty: ada.ty("Account"),
            fields: vec![
                (ada.field("Account", "key"), Value::text("work")),
                (ada.field("Account", "address"), Value::text(ADDRESS)),
                (ada.field("Account", "name"), Value::text("Mine")),
            ],
        }]);
        ada.origin(vec![OriginWrite::Insert {
            owner: ada.root.clone(),
            field: ada.field("Calendars", "calendars"),
            ty: ada.ty("Calendar"),
            fields: vec![
                (ada.field("Calendar", "key"), Value::text("/dav/work/")),
                (ada.field("Calendar", "account"), Value::text("work")),
                (ada.field("Calendar", "name"), Value::text("Work")),
                (ada.field("Calendar", "writable"), Value::Bool(true)),
            ],
        }]);
        for agent in ["ada", "bo"] {
            ada.replica.host.admit_agent(&assistant_of(agent));
        }
        ada
    }

    fn berlin(doc: Workspace) -> Self {
        let ada = Self::open(doc);
        ada.replica
            .host
            .set_clock(|| "2026-12-25T09:00:00Z".to_owned());
        ada.replica.host.set_zone(|| 3600);
        ada.replica
            .host
            .runtime()
            .set_zone_name(|| Some("Europe/Berlin".to_owned()));
        ada
    }

    /// Invoke on the root with the same named arguments and defaults as a published call.
    fn published(&self, name: &str, args: serde_json::Value) -> Value {
        self.published_answering(name, args, None)
    }

    /// The dispatch in this fixture records each question. Only the named step is
    /// approved, and its real result resumes the caller's suspended transaction.
    fn published_answering(
        &self,
        name: &str,
        args: serde_json::Value,
        approve: Option<&str>,
    ) -> Value {
        let action = self.action(name);
        self.replica
            .carry(
                APP,
                &self.meta().kind_of("Calendars"),
                &action,
                Some(&self.root.id_string()),
                args.as_object().unwrap(),
                None,
                None,
            )
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        self.replica.commit();
        if let Some(step) = approve {
            let waiting = self.replica.host.take_waiting().expect("a question");
            let run = waiting.run.unwrap();
            let Some(Invocation::Action {
                app,
                name,
                args,
                target,
                asks: true,
                ..
            }) = self.asks.0.borrow().last().cloned()
            else {
                panic!("expected an action to approve");
            };
            assert_eq!(app, APP);
            assert_eq!(name, step);
            assert_eq!(target.as_ref(), Some(&self.root));
            let args = args.into_iter().map(|(_, v)| v).collect();
            let InvokeOutcome::Done(value) = self.allowed(&herself(), &name, args).unwrap() else {
                panic!("the approved action did not run");
            };
            let resumed = self
                .replica
                .host
                .runtime()
                .answer_call(&run, Invoked::Done(value))
                .unwrap();
            self.replica.commit();
            let RunOutcome::Done(value) = resumed else {
                panic!("the original action did not finish")
            };
            return value;
        }
        self.replica
            .host
            .take_returned(&action)
            .unwrap_or_else(|| panic!("{name} did not finish: {:?}", self.asks.0.borrow()))
    }

    fn busy(&self, day: &str) -> Vec<(String, String)> {
        let Value::List(times) = self.published("busy", json!({"from": day, "to": day})) else {
            panic!("expected busy times");
        };
        times
            .into_iter()
            .map(|time| {
                let Value::Rec(block) = time else {
                    panic!("expected a busy time: {time:?}")
                };
                let at = |field| {
                    block.fields[&self.field("Busy", field)]
                        .as_text()
                        .unwrap()
                        .to_owned()
                };
                (at("start"), at("end"))
            })
            .collect()
    }

    fn meta(&self) -> tilolang::PackageMeta {
        self.replica.host.package(APP).expect("Calendar runs").meta
    }

    fn ty(&self, name: &str) -> String {
        self.meta()
            .types
            .iter()
            .find(|ty| ty.name == name)
            .unwrap_or_else(|| panic!("Calendar declares {name}"))
            .id
            .clone()
    }

    fn field(&self, ty: &str, name: &str) -> String {
        self.meta()
            .types
            .iter()
            .find(|declared| declared.name == ty)
            .and_then(|declared| declared.fields.iter().find(|field| field.name == name))
            .unwrap_or_else(|| panic!("{ty} declares {name}"))
            .id
            .clone()
    }

    fn action(&self, name: &str) -> String {
        self.meta()
            .actions
            .iter()
            .find(|action| action.name == name)
            .unwrap_or_else(|| panic!("Calendar declares {name}"))
            .id
            .clone()
    }

    /// One case of a Calendar enum, as the value an action takes.
    fn enum_case(&self, name: &str, case: &str) -> Value {
        let package = self.replica.host.package(APP).expect("Calendar runs");
        let ids = tilolang::IdsLock::parse(&package.ids).expect("the ids lock reads");
        Value::Enum(tilolang_runtime::EnumValue {
            ty: ids
                .get(name)
                .unwrap_or_else(|| panic!("Calendar has no {name}"))
                .to_owned(),
            variant: ids
                .get(&format!("{name}.{case}"))
                .unwrap_or_else(|| panic!("{name} has no case {case}"))
                .to_owned(),
            fields: std::collections::BTreeMap::new(),
        })
    }

    /// What her calendar server sent, written as the calendar origin writes it.
    fn origin(&self, writes: Vec<OriginWrite>) -> Vec<Option<ResourceRef>> {
        let made = self
            .replica
            .host
            .runtime()
            .apply_origin("caldav", writes, None)
            .expect("the origin writes");
        self.replica.commit();
        made
    }

    fn items(&self, field: &str) -> Vec<ResourceRef> {
        match self
            .replica
            .host
            .runtime()
            .read(&self.root, &self.field("Calendars", field))
            .unwrap()
        {
            Value::List(items) => items
                .into_iter()
                .filter_map(|item| match item {
                    Value::Ref(r) => Some((*r.target).clone()),
                    _ => None,
                })
                .collect(),
            other => panic!("{field} reads {other:?}"),
        }
    }

    fn work(&self) -> ResourceRef {
        self.items("calendars")
            .into_iter()
            .find(|k| self.text(k, "Calendar", "account") == "work")
            .expect("her Work calendar")
    }

    fn text(&self, at: &ResourceRef, ty: &str, field: &str) -> String {
        match self
            .replica
            .host
            .runtime()
            .read(at, &self.field(ty, field))
            .unwrap()
        {
            Value::Text(text) => text,
            other => panic!("{field} reads {other:?}"),
        }
    }

    /// An entry her server holds in her Work calendar, as another client of hers left it: it
    /// came from the server, and nobody here put it in. `invites` names the people it invites,
    /// `organizer` who organises it.
    fn entry_from_her_server(
        &self,
        uid: &str,
        title: &str,
        organizer: &str,
        invites: &[&str],
    ) -> ResourceRef {
        let event = self
            .origin(vec![OriginWrite::Insert {
                owner: self.root.clone(),
                field: self.field("Calendars", "events"),
                ty: self.ty("Event"),
                fields: vec![
                    (self.field("Event", "key"), Value::text(uid)),
                    (
                        self.field("Event", "href"),
                        Value::text(format!("/dav/work/{uid}.ics")),
                    ),
                    (self.field("Event", "title"), Value::text(title)),
                    (
                        self.field("Event", "start"),
                        Value::text("2026-11-20T10:00:00"),
                    ),
                    (
                        self.field("Event", "end"),
                        Value::text("2026-11-20T11:00:00"),
                    ),
                    (self.field("Event", "day"), Value::text("2026-11-20")),
                    (self.field("Event", "end_day"), Value::text("2026-11-20")),
                    (self.field("Event", "organizer"), Value::text(organizer)),
                    (
                        self.field("Event", "calendar"),
                        Value::Opt(Some(Box::new(Value::resource(&self.work())))),
                    ),
                ],
            }])
            .remove(0)
            .expect("the entry");
        for address in invites {
            self.origin(vec![OriginWrite::Insert {
                owner: event.clone(),
                field: self.field("Event", "attendees"),
                ty: self.ty("Attendee"),
                fields: vec![
                    (self.field("Attendee", "name"), Value::text(*address)),
                    (self.field("Attendee", "email"), Value::text(*address)),
                ],
            }]);
        }
        event
    }

    fn categories(&self, at: &ResourceRef) -> Vec<String> {
        match self
            .replica
            .host
            .runtime()
            .read(at, &self.field("Event", "categories"))
            .unwrap()
        {
            Value::List(items) => items
                .into_iter()
                .map(|item| match item {
                    Value::Text(text) => text,
                    other => panic!("a category reads {other:?}"),
                })
                .collect(),
            other => panic!("categories read {other:?}"),
        }
    }

    /// `who`'s call of `action` with `args`, as the dispatch hands it over unanswered.
    fn call(
        &self,
        who: &Actor,
        action: &str,
        args: Vec<Value>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        let outcome = self
            .replica
            .host
            .runtime()
            .invoke_action(who, (self.action(action).as_str(), args));
        self.replica.commit();
        outcome
    }

    /// `who`'s call once its person allowed it, as the dispatch delivers it again.
    fn allowed(
        &self,
        who: &Actor,
        action: &str,
        args: Vec<Value>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        let outcome = self.replica.host.runtime().invoke_approved_through(
            who,
            None,
            (self.action(action).as_str(), args),
            None,
        );
        self.replica.commit();
        outcome
    }

    /// Why the guard of `action` refuses `who` on `at`, if it does: what the catalogue says of
    /// the action before anybody is asked about it.
    fn refusal(&self, action: &str, at: &ResourceRef, who: &Actor) -> Option<String> {
        self.replica
            .host
            .runtime()
            .refusal(&self.action(action), at, who)
            .expect("the guard reads")
    }

    fn filing(at: &ResourceRef, categories: &[&str]) -> Vec<Value> {
        vec![
            Value::resource(at),
            Value::List(categories.iter().map(|c| Value::text(*c)).collect()),
        ]
    }

    fn taking_in(&self, text: &str) -> Vec<Value> {
        vec![Value::resource(&self.root), Value::text(text)]
    }

    fn entry_under(&self, uid: &str) -> Option<ResourceRef> {
        self.items("events")
            .into_iter()
            .find(|e| self.text(e, "Event", "key") == uid)
    }
}

fn asked(what: &str, outcome: Result<InvokeOutcome, RuntimeError>) {
    assert!(
        matches!(outcome, Ok(InvokeOutcome::Asked(_))),
        "{what} waits for its person's answer: {outcome:?}"
    );
}

fn refused(what: &str, outcome: Result<InvokeOutcome, RuntimeError>) -> String {
    match outcome {
        Err(RuntimeError::Trap(reason)) => reason,
        other => panic!("{what} is refused: {other:?}"),
    }
}

/// An invitation `organizer` sends, as a message carries it under `method`.
fn invitation(method: &str, uid: &str, organizer: &str, invited: &[&str]) -> String {
    use std::fmt::Write as _;
    let people = invited.iter().fold(String::new(), |mut people, address| {
        let _ = write!(
            people,
            "ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{address}\r\n"
        );
        people
    });
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n\
         SUMMARY:Offsite\r\nDTSTART;TZID=Europe/Berlin:20261119T140000\r\nDURATION:PT30M\r\n\
         ORGANIZER;CN=Organiser:mailto:{organizer}\r\n{people}END:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// What the field `field` of `at`, a resource of `ty`, names: the id of the resource it
/// links to, or none for a field that names nothing.
fn linked(ada: &Ada, at: &ResourceRef, ty: &str, field: &str) -> Option<String> {
    match ada
        .replica
        .host
        .runtime()
        .read(at, &ada.field(ty, field))
        .unwrap()
    {
        Value::Opt(Some(inner)) => match *inner {
            Value::Ref(r) => Some(r.target.id_string()),
            _ => None,
        },
        _ => None,
    }
}

#[test]
fn local_events_only_block_their_own_day_after_reopening() {
    let start = "2026-12-28T10:00:00+01:00";
    for (action, args) in [
        (
            "new_event",
            json!({"title": "Planning", "at": start, "minutes": 20}),
        ),
        (
            "new_between",
            json!({"start": start, "end": "2026-12-28T10:20:00+01:00"}),
        ),
    ] {
        let ada = Ada::berlin(Workspace::new());
        assert!(ada.items("accounts").is_empty());
        let made = ada.published_answering(
            action,
            args,
            (action == "new_between").then_some("new_event"),
        );
        assert!(ada.replica.host.runtime().pending_effects().is_empty());

        let ada = Ada::berlin(ada.replica.doc.fork());
        let events = ada.items("events");
        let [event] = events.as_slice() else {
            panic!("{action}: {events:?}")
        };
        assert_eq!(target(&made), *event);
        assert_eq!(
            linked(&ada, event, "Event", "calendar"),
            Some(ada.items("calendars")[0].id_string())
        );
        assert_eq!(ada.replica.versions(event)[0].who, Some(herself()));
        let field = |key| ada.text(event, "Event", key);
        assert_eq!(field("start"), "2026-12-28T10:00:00");
        assert_eq!(field("end"), "2026-12-28T10:20:00");
        assert_eq!(field("day"), "2026-12-28");
        assert_eq!(field("end_day"), "2026-12-28");
        assert_eq!(field("timezone"), "floating");
        assert_eq!(
            ada.busy("2026-12-28"),
            [("2026-12-28T09:00:00Z".into(), "2026-12-28T09:20:00Z".into())]
        );
        for day in ["2026-12-25", "2026-12-27", "2026-12-29"] {
            assert!(ada.busy(day).is_empty(), "{action} blocked {day}");
        }
    }
}

#[test]
fn an_instant_on_the_previous_utc_date_stays_on_the_local_day() {
    let ada = Ada::berlin(Workspace::new());
    ada.published(
        "new_event",
        json!({"at": "2026-12-27T23:10:00Z", "minutes": 15}),
    );
    assert!(ada.busy("2026-12-27").is_empty());
    assert_eq!(
        ada.busy("2026-12-28"),
        [("2026-12-27T23:10:00Z".into(), "2026-12-27T23:25:00Z".into())]
    );
    assert!(ada.busy("2026-12-29").is_empty());
}

#[test]
fn a_local_invitation_uses_the_file_importer_once_per_uid() {
    let ada = Ada::berlin(Workspace::new());
    ada.replica
        .host
        .runtime()
        .set_blobs(crate::common::MemoryBlobs::new());
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\n\
        UID:lunch@example.test\r\nSUMMARY:Lunch\r\nDTSTART;TZID=Europe/Berlin:20261228T120000\r\n\
        DTEND;TZID=Europe/Berlin:20261228T122000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    for _ in 0..2 {
        ada.published_answering("take_invitation", json!({"text": text}), Some("import_ics"));
    }
    assert!(ada.replica.host.runtime().pending_effects().is_empty());
    let ada = Ada::berlin(ada.replica.doc.fork());
    assert_eq!(ada.items("events").len(), 1);
    let event = ada.entry_under("lunch@example.test").unwrap();
    assert_eq!(ada.replica.versions(&event)[0].who, Some(herself()));
    assert_eq!(ada.text(&event, "Event", "timezone"), "Europe/Berlin");
    assert_eq!(
        ada.busy("2026-12-28"),
        [("2026-12-28T11:00:00Z".into(), "2026-12-28T11:20:00Z".into())]
    );
    assert!(ada.busy("2026-12-27").is_empty());
    assert!(ada.busy("2026-12-29").is_empty());
}

#[test]
fn a_local_week_drag_can_span_midnight() {
    let ada = Ada::berlin(Workspace::new());
    ada.replica.call(
        APP,
        "go_to_day",
        vec![
            Value::resource(&ada.root),
            Value::text("2026-12-28T12:00:00Z"),
        ],
    );
    let mut week = ada.replica.view(APP);
    assert!(week.show_place("week").unwrap());
    week.poll_patches().unwrap();
    let grid = week.tree().first_of_kind("ui.Timeline").unwrap();
    let range = Value::List(vec![
        Value::text("2026-12-28T22:50:00Z"),
        Value::text("2026-12-28T23:10:00Z"),
    ]);
    week.fire_with(&grid.key, "created", Some(&range)).unwrap();
    assert_eq!(ada.items("events").len(), 1);
    assert!(ada.busy("2026-12-27").is_empty());
    for day in ["2026-12-28", "2026-12-29"] {
        assert_eq!(
            ada.busy(day),
            [("2026-12-28T22:50:00Z".into(), "2026-12-28T23:10:00Z".into())]
        );
    }
    assert!(ada.busy("2026-12-30").is_empty());
}

#[test]
fn a_range_respects_the_caller_and_the_default_calendars_account() {
    let ada = Ada::new();
    let range = |who: &Actor| {
        ada.call(
            who,
            "new_between",
            vec![
                Value::resource(&ada.root),
                Value::text("2026-12-28T09:00:00Z"),
                Value::text("2026-12-28T09:20:00Z"),
            ],
        )
    };
    assert!(matches!(
        range(&Actor::from(MemberId::person("zed"))),
        Ok(InvokeOutcome::Denied)
    ));
    asked("an agent's range", range(&assistant_of("ada").actor));
    assert!(ada.items("events").is_empty());

    // Only the account's calendar remains. No connection is running in this fixture.
    ada.origin(vec![OriginWrite::Remove {
        owner: ada.root.clone(),
        field: ada.field("Calendars", "calendars"),
        item: ada.items("calendars")[0].clone(),
    }]);
    assert_eq!(ada.items("calendars"), [ada.work()]);
    let Ok(InvokeOutcome::Waits { run, .. }) = range(&herself()) else {
        panic!("a connected calendar still needs approval");
    };
    let answer = ada
        .replica
        .host
        .runtime()
        .answer_call(&run, Invoked::Refused("declined".into()));
    assert!(matches!(answer, Err(RuntimeError::Denied(_))));
    assert!(ada.items("events").is_empty());

    // A calendar may become read-only while the question is open. The actual
    // insertion must still check the destination after the person answers.
    let Ok(InvokeOutcome::Waits { .. }) = range(&herself()) else {
        panic!("expected a second question");
    };
    let Some(Invocation::Action { name, args, .. }) = ada.asks.0.borrow().last().cloned() else {
        panic!("expected a delegated edit");
    };
    assert_eq!(name, "new_event");
    ada.origin(vec![OriginWrite::Set {
        target: ada.work(),
        fields: vec![(ada.field("Calendar", "writable"), Value::Bool(false))],
    }]);
    let edit = ada.allowed(
        &herself(),
        &name,
        args.into_iter().map(|(_, v)| v).collect(),
    );
    assert!(refused("a read-only calendar", edit).contains("reading only"));
    assert!(ada.items("events").is_empty());
}

#[test]
fn editing_weekdays_keeps_the_start_day_interval_and_limit() {
    let ada = Ada::new();
    let event = ada.entry_from_her_server("standup@example.org", "Standup", "", &[]);
    let change = |action, value| ada.call(&herself(), action, vec![Value::resource(&event), value]);
    change("repeat", ada.enum_case("Repeat", "weekly")).expect("repeat on Fridays");
    change("repeat_every", Value::Int(2)).expect("every other week");
    change("repeat_count_text", Value::text("8")).expect("eight times");
    change("toggle_weekday", Value::text("MO")).expect("add Monday");
    assert_eq!(
        ada.text(&event, "Event", "recurrence"),
        "FREQ=WEEKLY;BYDAY=MO,FR"
    );
    change("toggle_weekday", Value::text("FR")).expect("drop Friday");
    assert_eq!(
        ada.text(&event, "Event", "recurrence"),
        "FREQ=WEEKLY;BYDAY=MO"
    );
    let read = |field| {
        ada.replica
            .host
            .runtime()
            .read(&event, &ada.field("Event", field))
            .unwrap()
    };
    assert_eq!(read("recurrence_every"), Value::Int(2));
    assert_eq!(read("recurrence_count"), Value::some(Value::Int(8)));
}

#[test]
fn moving_an_overnight_end_keeps_the_clock_and_refuses_a_backwards_interval() {
    let ada = Ada::new();
    let event = ada.entry_from_her_server("trip@example.org", "Trip", "", &[]);
    let change = |action, at: &str| {
        ada.call(
            &herself(),
            action,
            vec![Value::resource(&event), Value::text(at)],
        )
    };
    change("change_end", "2026-11-21T08:00:00Z").expect("end the next morning");
    refused(
        "ending before departure",
        change("end_on_day", "2026-11-20"),
    );
    assert_eq!(ada.text(&event, "Event", "end"), "2026-11-21T08:00:00");
    assert_eq!(ada.text(&event, "Event", "end_day"), "2026-11-21");
    change("end_on_day", "2026-11-22").expect("extend by one day");
    assert_eq!(ada.text(&event, "Event", "end"), "2026-11-22T08:00:00");
}

tilo_test_env::scenario! {
    fn every_members_agent_asks_and_changes_only_what_it_put_in;

    phase an_agents_filing_goes_by_its_grants_and_hers_runs_as_she_makes_it;
    {
        let ada = Ada::new();
        let board = ada.entry_from_her_server("board-7@example.org", "Board meeting", "", &[]);
        let assistant = assistant_of("ada").actor;

        // Filing sets a field the server takes back, so it is undoable: her assistant files
        // what she entered herself as its grants allow, and nobody is asked.
        let filed = ada.call(&assistant, "set_categories", Ada::filing(&board, &["Board", "Quarter"]));
        assert!(matches!(filed, Ok(InvokeOutcome::Done(_))), "{filed:?}");
        assert_eq!(ada.categories(&board), ["Board", "Quarter"]);
        assert_eq!(ada.asks.count(), 0, "a field undo sets back asks nobody");

        // Her own filing runs as she makes it.
        let hers = ada.call(&herself(), "set_categories", Ada::filing(&board, &["Board"]));
        assert!(matches!(hers, Ok(InvokeOutcome::Done(_))), "{hers:?}");
        assert_eq!(ada.categories(&board), ["Board"]);
        assert_eq!(ada.asks.count(), 0, "her own change asks her nothing");

        // Another member's agent acts by that member's grants, not her own: Bo edits this
        // workspace, and what his agent files here lands as his change.
        let bos = ada.call(
            &assistant_of("bo").actor,
            "set_categories",
            Ada::filing(&board, &["Bo's"]),
        );
        assert!(matches!(bos, Ok(InvokeOutcome::Done(_))), "{bos:?}");
        assert_eq!(ada.categories(&board), ["Bo's"]);

        // Somebody who is no member of the workspace is nobody to its calendar.
        let stranger = Actor::from(MemberId::person("zed"));
        let theirs = ada.call(&stranger, "set_categories", Ada::filing(&board, &["Zed's"]));
        assert!(matches!(theirs, Ok(InvokeOutcome::Denied)), "{theirs:?}");
        assert_eq!(ada.categories(&board), ["Bo's"]);
    }

    phase what_she_entered_herself_is_not_her_assistants_to_change_or_remove;
    {
        let ada = Ada::new();
        let board = ada.entry_from_her_server("board-7@example.org", "Board meeting", "", &[]);
        let assistant = assistant_of("ada").actor;
        let why = ada
            .refusal("organize", &board, &assistant)
            .expect("her own entry is refused to her assistant before she is asked");
        assert!(why.contains("its person"), "{why}");
        assert_eq!(ada.refusal("organize", &board, &herself()), None, "she changes what is hers");
        // Removing it, even were she asked, takes nothing out.
        let why = refused(
            "removing her own entry",
            ada.allowed(&assistant, "remove", vec![Value::resource(&board)]),
        );
        assert!(why.contains("its person"), "{why}");
        assert!(ada.entry_under("board-7@example.org").is_some(), "the entry stays");
        // She removes it herself.
        let hers = ada.call(&herself(), "remove", vec![Value::resource(&board)]);
        assert!(matches!(hers, Ok(InvokeOutcome::Done(_))), "{hers:?}");
        assert!(ada.entry_under("board-7@example.org").is_none());
    }

    phase filing_what_she_invites_others_to_is_not_her_assistants;
    {
        let ada = Ada::new();
        let dinner = ada.entry_from_her_server("dinner-3@example.org", "Dinner", ADDRESS, &["bo@example.test"]);
        let why = ada
            .refusal("set_categories", &dinner, &assistant_of("ada").actor)
            .expect("an entry she invites others to is refused to her assistant");
        assert!(why.contains("its person"), "{why}");
        assert_eq!(ada.refusal("set_categories", &dinner, &herself()), None);
        assert_eq!(ada.asks.count(), 0, "she is not asked to allow what would have her server write to people");
    }

    phase an_invitation_goes_in_once_she_allowed_it_and_is_its_agents_own;
    {
        let ada = Ada::new();
        let assistant = assistant_of("ada").actor;
        let offsite = invitation("REQUEST", "offsite-9@example.org", "bo@example.test", &[ADDRESS, "cy@example.test"]);

        asked("an invitation put in", ada.call(&assistant, "take_invitation", ada.taking_in(&offsite)));
        assert!(ada.entry_under("offsite-9@example.org").is_none(), "nothing goes in unallowed");
        let shown = ada.asks.shown();
        assert!(
            shown.iter().any(|(_, value)| value.contains("ORGANIZER;CN=Organiser:mailto:bo@example.test")
                && value.contains("cy@example.test")),
            "she reads who sends it and whom it invites: {shown:?}"
        );

        let made = ada.allowed(&assistant, "take_invitation", ada.taking_in(&offsite));
        assert!(matches!(made, Ok(InvokeOutcome::Done(_))), "{made:?}");
        let its_own = ada.entry_under("offsite-9@example.org").expect("the invitation went in");
        assert_eq!(ada.text(&its_own, "Event", "organizer"), "bo@example.test");
        assert_eq!(ada.refusal("organize", &its_own, &assistant), None, "what it put in is its own to change");

        // Its sender's later version goes in once she allowed it; a cancellation from somebody
        // else takes nothing out.
        let later = invitation("REQUEST", "offsite-9@example.org", "bo@example.test", &[ADDRESS]);
        let moved = ada.allowed(&assistant, "take_invitation", ada.taking_in(&later));
        assert!(matches!(moved, Ok(InvokeOutcome::Done(_))), "{moved:?}");
        let forged = invitation("CANCEL", "offsite-9@example.org", "mallory@elsewhere.test", &[ADDRESS]);
        let why = refused("a cancellation from another sender", ada.allowed(&assistant, "take_invitation", ada.taking_in(&forged)));
        assert!(why.contains("sender"), "{why}");
        assert!(ada.entry_under("offsite-9@example.org").is_some());
    }

    phase an_invitation_that_names_people_shows_her_every_address_before_it_goes_in;
    {
        let ada = Ada::new();
        let assistant = assistant_of("ada").actor;
        let rows = |shown: Vec<(String, String)>, label: &str| -> Vec<String> {
            shown
                .into_iter()
                .filter(|(l, _)| l == label)
                .map(|(_, value)| value)
                .collect()
        };
        let dinner = invitation("REQUEST", "dinner-3@example.org", "bo@example.test", &[ADDRESS, "eve@elsewhere.test"]);

        // Her assistant's call waits for her, showing how many addresses it names, who
        // organises it and each address it invites.
        asked("an invitation that names people", ada.call(&assistant, "take_invitation", ada.taking_in(&dinner)));
        let shown = ada.asks.shown();
        assert_eq!(rows(shown.clone(), "Addresses named"), ["3"], "{shown:?}");
        assert_eq!(rows(shown.clone(), "Organised by"), ["bo@example.test"], "{shown:?}");
        assert_eq!(rows(shown.clone(), "Invites"), [format!("{ADDRESS}\neve@elsewhere.test")], "{shown:?}");
        assert!(ada.entry_under("dinner-3@example.org").is_none(), "nothing unallowed");

        // Bo's agent is asked about the same rows; somebody who is no member is nobody here.
        asked(
            "another member's agent",
            ada.call(&assistant_of("bo").actor, "take_invitation", ada.taking_in(&dinner)),
        );
        assert_eq!(ada.asks.count(), 2);
        assert_eq!(rows(ada.asks.shown(), "Organised by"), ["bo@example.test"]);
        let stranger = Actor::from(MemberId::person("zed"));
        let theirs = ada.call(&stranger, "take_invitation", ada.taking_in(&dinner));
        assert!(matches!(theirs, Ok(InvokeOutcome::Denied)), "{theirs:?}");

        // More addresses than one question shows, and an address she could misread: refused
        // with nobody asked.
        let guests: Vec<String> = (0..21).map(|guest| format!("guest{guest}@example.test")).collect();
        let guests: Vec<&str> = guests.iter().map(String::as_str).collect();
        let crowd = invitation("REQUEST", "crowd-5@example.org", "bo@example.test", &guests);
        let why = format!(
            "{:?}",
            ada.call(&assistant, "take_invitation", ada.taking_in(&crowd)).expect_err("too many to show")
        );
        assert!(why.contains("22 addresses"), "{why}");
        let misread = invitation("REQUEST", "misread-6@example.org", "bo@example.test", &["b\u{f6}@example.test"]);
        let why = format!(
            "{:?}",
            ada.call(&assistant, "take_invitation", ada.taking_in(&misread)).expect_err("one she could misread")
        );
        assert!(why.contains("plain ASCII"), "{why}");
        assert_eq!(ada.asks.count(), 2, "she is asked nothing about what cannot be shown whole");
        assert!(ada.entry_under("crowd-5@example.org").is_none() && ada.entry_under("misread-6@example.org").is_none());

        // Her own word asks her nothing, whatever it names.
        let hers = ada.call(&herself(), "take_invitation", ada.taking_in(&crowd));
        assert!(matches!(hers, Ok(InvokeOutcome::Done(_))), "{hers:?}");
        assert_eq!(ada.asks.count(), 2);

        // Inviting somebody to an entry its assistant put in shows her the entry, who organises
        // it, who comes already and whom it would invite.
        let made = ada.allowed(&assistant, "take_invitation", ada.taking_in(&dinner));
        assert!(matches!(made, Ok(InvokeOutcome::Done(_))), "{made:?}");
        let its_own = ada.entry_under("dinner-3@example.org").expect("the invitation went in");
        asked(
            "inviting somebody",
            ada.call(
                &assistant,
                "invite",
                vec![Value::resource(&its_own), Value::text("Cy"), Value::text("cy@example.test")],
            ),
        );
        let shown = ada.asks.shown();
        assert_eq!(rows(shown.clone(), "Title"), ["Offsite"], "{shown:?}");
        assert_eq!(rows(shown.clone(), "Organizer"), ["bo@example.test"], "{shown:?}");
        assert_eq!(rows(shown.clone(), "Email"), ["cy@example.test"], "{shown:?}");
        assert_eq!(rows(shown, "Guests"), [""], "nobody comes yet");
    }

    phase every_members_agent_reads_the_calendars_and_their_notes_and_changes_nothing;
    {
        let ada = Ada::new();
        let review = ada.entry_from_her_server("review-1@example.test", "Review", "bo@elsewhere.test", &[ADDRESS]);
        ada.origin(vec![OriginWrite::Set {
            target: review.clone(),
            fields: vec![(ada.field("Event", "notes"), Value::text("Bring the numbers, all of them."))],
        }]);
        let read = |reader: &Actor| {
            ada.replica.host.read_resource(
                &tilolang_tilo::ReadAsk::of(Some(&tilolang_tilo::naming::resource_id(APP, &review.id_string()))),
                &ada.replica.host.reads_for(reader),
            )
        };
        for (who, caller) in [("her assistant", assistant_of("ada")), ("Bo's agent", assistant_of("bo"))] {
            let entry = read(&caller.reader()).unwrap_or_else(|why| panic!("{who} reads the entry: {why}"));
            let text = entry.to_string();
            assert!(text.contains("Review"), "{who}: {text}");
            assert!(text.contains("Bring the numbers, all of them."), "{who} reads its notes: {text}");
        }
        for stranger in [Actor::from(MemberId::person("zed")), Actor::from(MemberId::agent("assistant", "zed"))] {
            assert!(read(&stranger).is_err(), "{stranger:?} reads nothing of the workspace's calendars");
        }
        assert!(ada.replica.host.runtime().pending_effects().is_empty(), "a read tells her server nothing");
        assert_eq!(ada.asks.count(), 0, "and asks nobody");
    }

    phase busy_times_are_read_by_the_workspaces_members_and_their_agents_alone;
    {
        let ada = Ada::new();
        ada.entry_from_her_server("review-1@example.test", "Review", "bo@elsewhere.test", &[ADDRESS]);
        let week = |who: &Actor| {
            ada.call(
                who,
                "busy",
                vec![
                    Value::resource(&ada.root),
                    Value::text("2026-11-16"),
                    Value::text("2026-11-22"),
                ],
            )
        };
        for (who, caller) in [
            ("she", herself()),
            ("her assistant", assistant_of("ada").actor),
            ("Bo's agent", assistant_of("bo").actor),
        ] {
            match week(&caller) {
                Ok(InvokeOutcome::Done(Value::List(taken))) => {
                    assert_eq!(taken.len(), 1, "{who} reads the one time the week holds taken: {taken:?}");
                    let shown = format!("{taken:?}");
                    assert!(!shown.contains("Review"), "a busy time says nothing of what the entry is: {shown}");
                }
                other => panic!("{who} reads when the calendars are busy: {other:?}"),
            }
        }
        let theirs = week(&Actor::from(MemberId::person("zed")));
        assert!(matches!(theirs, Ok(InvokeOutcome::Denied)), "who is no member reads nothing: {theirs:?}");
        let agents = week(&Actor::from(MemberId::agent("assistant", "zed")));
        assert!(matches!(agents, Ok(InvokeOutcome::Denied)), "nor does their agent: {agents:?}");
        assert_eq!(ada.asks.count(), 0, "a read asks nobody");
        assert!(ada.replica.host.runtime().pending_effects().is_empty(), "and tells her server nothing");
    }

    phase an_invitation_her_assistant_did_not_put_in_is_not_its_to_change;
    {
        let ada = Ada::new();
        // Bo's review, as her calendar server filed it.
        ada.entry_from_her_server("review-5@example.org", "Review", "bo@example.test", &[ADDRESS]);
        let assistant = assistant_of("ada").actor;
        for method in ["CANCEL", "REQUEST"] {
            let text = invitation(method, "review-5@example.org", "bo@example.test", &[ADDRESS]);
            let why = refused(method, ada.allowed(&assistant, "take_invitation", ada.taking_in(&text)));
            assert!(why.contains("its person"), "{method}: {why}");
        }
        // She changes it by her own word.
        let hers = ada.call(
            &herself(),
            "take_invitation",
            ada.taking_in(&invitation("REQUEST", "review-5@example.org", "bo@example.test", &[ADDRESS])),
        );
        assert!(matches!(hers, Ok(InvokeOutcome::Done(_))), "{hers:?}");
        assert_eq!(ada.asks.count(), 0, "her own word asks her nothing");
    }

    phase a_calendar_connected_for_reading_only_refuses_every_change_before_anybody_is_asked;
    {
        // Her calendar account is connected for reading only: its server's calendar is one
        // that is not written, as the calendar origin writes it.
        let ada = Ada::new();
        ada.origin(vec![OriginWrite::Set {
            target: ada.work(),
            fields: vec![(ada.field("Calendar", "writable"), Value::Bool(false))],
        }]);
        let board = ada.entry_from_her_server("board-7@example.org", "Board meeting", "", &[]);
        let dinner = ada.entry_from_her_server("dinner-3@example.org", "Dinner", ADDRESS, &["bo@example.test"]);
        let guest = match ada
            .replica
            .host
            .runtime()
            .read(&dinner, &ada.field("Event", "attendees"))
            .unwrap()
        {
            Value::List(items) => items
                .into_iter()
                .find_map(|item| match item {
                    Value::Ref(r) => Some((*r.target).clone()),
                    _ => None,
                })
                .expect("Bo is invited"),
            other => panic!("the guests read {other:?}"),
        };
        let changes: Vec<(&str, &ResourceRef, Vec<Value>)> = vec![
            ("set_categories", &board, Ada::filing(&board, &["Board"])),
            ("organize", &board, vec![Value::resource(&board), Value::text("bo@example.test")]),
            ("set_categories", &dinner, Ada::filing(&dinner, &["Team"])),
            ("uninvite", &dinner, vec![Value::resource(&dinner), Value::resource(&guest)]),
            ("answer", &dinner, vec![Value::resource(&dinner), Value::resource(&guest), Value::text("accepted")]),
        ];

        // Her own change is refused in words that say why, before it runs.
        for (action, at, args) in &changes {
            let why = ada
                .refusal(action, at, &herself())
                .unwrap_or_else(|| panic!("{action} is refused to her before she is asked"));
            assert!(why.contains("reading only"), "{action}: {why}");
            let why = refused(action, ada.call(&herself(), action, args.clone()));
            assert!(why.contains("reading only"), "{action}: {why}");
        }
        let why = refused(
            "removing her own entry",
            ada.call(&herself(), "remove", vec![Value::resource(&board)]),
        );
        assert!(why.contains("reading only"), "{why}");

        // Her assistant's is refused before anybody is asked, also where she would allow it.
        let assistant = assistant_of("ada").actor;
        for (action, at, args) in &changes {
            assert!(ada.refusal(action, at, &assistant).is_some(), "{action}");
            refused(action, ada.allowed(&assistant, action, args.clone()));
        }
        assert_eq!(ada.asks.count(), 0, "nobody is asked about what is refused");

        // Nothing changed.
        assert!(ada.entry_under("board-7@example.org").is_some(), "the entry stays");
        assert!(ada.categories(&board).is_empty() && ada.categories(&dinner).is_empty());
        assert_eq!(ada.text(&board, "Event", "organizer"), "");
        assert_eq!(ada.text(&guest, "Attendee", "email"), "bo@example.test");
    }

    phase a_project_is_named_as_it_is_made_and_deleted_with_its_tasks;
    {
        let ada = Ada::new();
        let made = ada.allowed(
            &herself(),
            "new_project",
            vec![Value::resource(&ada.root), Value::text("Offsite")],
        );
        assert!(matches!(made, Ok(InvokeOutcome::Done(_))), "{made:?}");
        let projects = ada.items("projects");
        assert_eq!(projects.len(), 1, "the project is made");
        assert_eq!(ada.text(&projects[0], "Project", "name"), "Offsite");
        // A task made in it, and then the task and the project both deleted.
        let task = ada.allowed(
            &herself(),
            "new_task",
            vec![
                Value::resource(&ada.root),
                Value::some(Value::resource(&projects[0])),
                Value::none(),
                Value::text("Book the room"),
            ],
        );
        assert!(matches!(task, Ok(InvokeOutcome::Done(_))), "{task:?}");
        let tasks = ada.items("tasks");
        assert_eq!(tasks.len(), 1, "the task is made in the project");
        let filed = linked(&ada, &tasks[0], "Task", "project");
        assert_eq!(filed.as_deref(), Some(projects[0].id_string().as_str()), "the task names its project");
        let deleted = ada.allowed(
            &herself(),
            "remove_task",
            vec![Value::resource(&ada.root), Value::resource(&tasks[0])],
        );
        assert!(matches!(deleted, Ok(InvokeOutcome::Done(_))), "{deleted:?}");
        assert!(ada.items("tasks").is_empty(), "the task is deleted");
        let gone = ada.allowed(
            &herself(),
            "remove_project",
            vec![Value::resource(&ada.root), Value::resource(&projects[0])],
        );
        assert!(matches!(gone, Ok(InvokeOutcome::Done(_))), "{gone:?}");
        assert!(ada.items("projects").is_empty(), "the project is deleted");
    }

    phase an_event_moves_to_another_calendar_with_a_colour_and_is_rescheduled;
    {
        let ada = Ada::new();
        ada.origin(vec![OriginWrite::Insert {
            owner: ada.root.clone(),
            field: ada.field("Calendars", "calendars"),
            ty: ada.ty("Calendar"),
            fields: vec![
                (ada.field("Calendar", "key"), Value::text("/dav/personal/")),
                (ada.field("Calendar", "account"), Value::text("work")),
                (ada.field("Calendar", "name"), Value::text("Personal")),
                (ada.field("Calendar", "writable"), Value::Bool(true)),
            ],
        }]);
        let personal = ada
            .items("calendars")
            .into_iter()
            .find(|k| ada.text(k, "Calendar", "name") == "Personal")
            .expect("the Personal calendar");
        let event = ada.entry_from_her_server("move-1@example.test", "Stand-up", "", &[]);
        let moved = ada.allowed(
            &herself(),
            "move_to_calendar",
            vec![
                Value::resource(&event),
                Value::some(Value::resource(&personal)),
                Value::some(ada.enum_case("Color", "emerald")),
            ],
        );
        assert!(matches!(moved, Ok(InvokeOutcome::Done(_))), "{moved:?}");
        assert_eq!(
            linked(&ada, &event, "Event", "calendar").as_deref(),
            Some(personal.id_string().as_str()),
            "the event is in the calendar it moved to"
        );
        assert_eq!(ada.text(&event, "Event", "color"), "emerald", "with its own colour");
        // The colour the calendar is drawn in is set on the calendar itself.
        let painted = ada.allowed(
            &herself(),
            "set_calendar_color",
            vec![Value::resource(&personal), ada.enum_case("Color", "violet")],
        );
        assert!(matches!(painted, Ok(InvokeOutcome::Done(_))), "{painted:?}");
        assert_eq!(ada.text(&personal, "Calendar", "color"), "violet");
        // A new start and end together, and the day follows the start.
        let rescheduled = ada.allowed(
            &herself(),
            "reschedule",
            vec![
                Value::resource(&event),
                Value::text("2026-11-21T09:00:00Z"),
                Value::text("2026-11-21T10:30:00Z"),
            ],
        );
        assert!(matches!(rescheduled, Ok(InvokeOutcome::Done(_))), "{rescheduled:?}");
        assert_eq!(ada.text(&event, "Event", "start"), "2026-11-21T09:00:00");
        assert_eq!(ada.text(&event, "Event", "end"), "2026-11-21T10:30:00");
        assert_eq!(ada.text(&event, "Event", "day"), "2026-11-21");
    }

    phase an_invitation_is_prepared_in_mail_for_a_guest;
    {
        let ada = Ada::new();
        // A mail account, as the mail origin writes one.
        let mail_root = ada.replica.host.root_of("so.tilo.mail").expect("Mail runs");
        let mail = ada.replica.host.package("so.tilo.mail").expect("Mail runs");
        let field = |name: &str, in_ty: &str| {
            let declared = mail
                .meta
                .types
                .iter()
                .find(|declared| declared.name == in_ty)
                .unwrap_or_else(|| panic!("Mail declares {in_ty}"));
            declared
                .fields
                .iter()
                .find(|f| f.name == name)
                .unwrap_or_else(|| panic!("{in_ty} declares {name}"))
                .id
                .clone()
        };
        ada.replica
            .host
            .runtime()
            .apply_origin(
                "imap",
                vec![OriginWrite::Insert {
                    owner: mail_root.clone(),
                    field: field("accounts", "Mail"),
                    ty: {
                        let declared = mail
                            .meta
                            .types
                            .iter()
                            .find(|declared| declared.name == "Account")
                            .unwrap();
                        declared.id.clone()
                    },
                    fields: vec![
                        (field("key", "Account"), Value::text("mine")),
                        (field("address", "Account"), Value::text(ADDRESS)),
                        (field("name", "Account"), Value::text("Mine")),
                    ],
                }],
                None,
            )
            .expect("the mail origin writes");
        ada.replica.commit();
        let event = ada.entry_from_her_server("mail-1@example.test", "Offsite", "", &[]);
        let invited = ada.allowed(
            &herself(),
            "invite",
            vec![
                Value::resource(&event),
                Value::text("Cy"),
                Value::text("cy@example.test"),
            ],
        );
        assert!(matches!(invited, Ok(InvokeOutcome::Done(_))), "{invited:?}");
        let guest = match ada
            .replica
            .host
            .runtime()
            .read(&event, &ada.field("Event", "attendees"))
            .unwrap()
        {
            Value::List(items) => items
                .into_iter()
                .find_map(|item| match item {
                    Value::Ref(r) => Some((*r.target).clone()),
                    _ => None,
                })
                .expect("the guest it just invited"),
            other => panic!("attendees reads {other:?}"),
        };
        // Preparing the invitation in Mail writes a draft that carries it.
        let prepared = ada.allowed(
            &herself(),
            "invite_by_mail",
            vec![Value::resource(&event), Value::resource(&guest)],
        );
        assert!(matches!(prepared, Ok(InvokeOutcome::Done(_))), "{prepared:?}");
        let drafts = match ada
            .replica
            .host
            .runtime()
            .read(&mail_root, &field("drafts", "Mail"))
            .unwrap()
        {
            Value::List(items) => items.len(),
            other => panic!("drafts reads {other:?}"),
        };
        assert_eq!(drafts, 1, "Mail holds the invitation the calendar prepared");
    }

    phase a_calendar_is_kept_out_of_the_window_and_shown_again;
    {
        let ada = Ada::new();
        let work = ada.work();
        let hidden = ada.allowed(
            &herself(),
            "hide_calendar",
            vec![Value::resource(&ada.root), Value::resource(&work)],
        );
        assert!(matches!(hidden, Ok(InvokeOutcome::Done(_))), "{hidden:?}");
        let displays = ada.items("displays");
        assert_eq!(displays.len(), 1, "the person's own record keeps it");
        assert!(
            ada.text(&displays[0], "Display", "hidden").contains(&work.id_string()),
            "the calendar is kept out of the window"
        );
        let shown = ada.allowed(
            &herself(),
            "show_calendar",
            vec![Value::resource(&ada.root), Value::resource(&work)],
        );
        assert!(matches!(shown, Ok(InvokeOutcome::Done(_))), "{shown:?}");
        assert_eq!(
            ada.text(&displays[0], "Display", "hidden"),
            "",
            "and shown again"
        );
        // Showing a calendar the window keeps in it already says it is shown.
        let again = ada.allowed(
            &herself(),
            "show_calendar",
            vec![Value::resource(&ada.root), Value::resource(&work)],
        );
        assert!(again.is_err(), "a calendar the window shows is not shown again");
    }
}
