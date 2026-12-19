//! An app's resources moved into the workspace's store read what the app reads there: a root of
//! the platform's packages it does not run (`use tilo.workspace`, `workspace.members`), which
//! the seed that fills the store and every action invoked on it after read. What the app hands its
//! outside service stays routed to it across the move.

use crate::fixtures::{Replica, Workspace};
use tilo_service::Service as _;
use tilolang_service::ResourceService;

/// The app: its one action reads the workspace's members, a root of the package it names with
/// `use tilo.workspace`.
const APP: &str = "test.members";
const SOURCE: (&str, &str) = (
    r#"app test.members "Members"

use tilo.workspace as workspace

action anyone() -> Bool {
    not workspace.members.people.is_empty()
}
"#,
    "",
);

/// The workspace's store as the session hands it a service: the commands an app's resources are
/// kept by, answered by a workspace of this test's, decided by Ada's access under its policy.
pub(crate) struct Store(Workspace, tilo_action_policy::WorkspacePolicy);

impl Store {
    /// A workspace governed by `policy`, its people in its members' resource as the workspace
    /// would list them: this test's store keeps no governance of its own.
    fn governed(policy: tilo_action_policy::WorkspacePolicy) -> Self {
        let workspace = Workspace::new();
        let host = tilolang_tilo::host::Host::open(
            workspace.store(),
            tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            None,
            || None,
        )
        .expect("a host over the workspace");
        crate::fixtures::stage_people(&host, &policy);
        Self(workspace, policy)
    }

    /// Ada's own workspace: she is its only member.
    pub(crate) fn ada_alone() -> Self {
        Self::governed(tilo_action_policy::WorkspacePolicy::new("workspace", "ada"))
    }
}

impl tilo_service::WorkspaceStore for Store {
    fn command(&self, _app: &str, command: &[u8]) -> Result<Vec<u8>, String> {
        let command: collab_types::store::wire::Command =
            serde_json::from_slice(command).map_err(|error| error.to_string())?;
        let reply = self.0.command(command);
        serde_json::to_vec(&reply).map_err(|error| error.to_string())
    }

    fn access(&self) -> Option<tilo_action_policy::MemberAccess> {
        Some(tilo_action_policy::MemberAccess::person(
            self.1.clone(),
            "ada",
        ))
    }
}

/// A service moved into the workspace's store reads the workspace's members there: the packages
/// its app does not run are described again over the store it moved to, so the seed that fills
/// that store and every action invoked on it after read them as the app did on its own host.
#[test]
fn a_service_moved_into_the_workspace_reads_the_package_it_does_not_run() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[SOURCE]);
    let mut service = ResourceService::of_app(APP, ada.host, "ada");
    let store: std::rc::Rc<dyn tilo_service::WorkspaceStore> = std::rc::Rc::new(Store::ada_alone());
    service
        .keep_in_workspace(&store)
        .expect("the workspace takes the app's resources");
    let host = service.host();
    let package = host
        .package(APP)
        .expect("the app is loaded over the workspace");
    let action = package
        .meta
        .actions
        .iter()
        .find(|action| action.name == "anyone")
        .unwrap_or_else(|| {
            let held: Vec<(&str, &str)> = package
                .meta
                .actions
                .iter()
                .map(|action| (action.id.as_str(), action.name.as_str()))
                .collect();
            panic!("the app's action: {held:?}")
        })
        .id
        .clone();
    let actor = tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"));
    match host
        .runtime()
        .invoke_action(&actor, (action.as_str(), vec![]))
    {
        Ok(tilolang_runtime::InvokeOutcome::Done(anyone)) => assert_eq!(
            anyone,
            tilolang_runtime::Value::Bool(true),
            "the action ran, and read the workspace's members as its policy names them: Ada"
        ),
        other => panic!("the moved service reads the workspace's members: {other:?}"),
    }
}

/// The talk app's ids, which every compile of it shares: a root is found by its type's id, so
/// the session that seeds it and the one that opens it again read one talk.
const TALK_IDS: &str = "Line = tlkline1
Line.said = tlksaid1
Talk = tlktalk1
Talk.lines = tlklins1
";

/// An app whose first scenario writes a line as the person running it, then one as `by`, then
/// one as the person again.
fn talk(by: &str) -> String {
    format!(
        r#"app test.talk "Talk"

type Line {{
    said: Text
}}

type Talk {{
    lines: Collection<Line>
}}

root Talk

default view talk for Talk

view talk(t: Talk) {{
    text("{{t.lines.len()}} lines")
}}

action write(t: Talk, said: Text) -> Line {{
    t.lines.insert(Line(said: said))
}}

/// What the talk's lines say, oldest first.
action said() -> Text {{
    let t = root Talk
    t.lines.map(l -> l.said).join(" | ")
}}

scenario "a morning" {{
    let t = root Talk
    invoke(write(t, "Morning, from me"))
    invoke(write(t, "Morning, from someone else"), by: person("{by}"))
    invoke(write(t, "Anyone there?"))
}}
"#
    )
}

/// Seed `talk(by)`'s app into a workspace of `policy` as Ada, as a session seeds an app it
/// moves there: its first scenario, run as her. What the move was refused with, and what the
/// workspace's talk says after, as another of Ada's devices reads it.
fn seed_as_ada(
    by: &str,
    policy: tilo_action_policy::WorkspacePolicy,
) -> (Result<bool, String>, String) {
    let (mut service, source) = talk_service(by);
    let held = std::rc::Rc::new(Store::governed(policy));
    let store: std::rc::Rc<dyn tilo_service::WorkspaceStore> = held;
    let refused = service.keep_in_workspace(&store);
    (refused, said_in(&source, &store))
}

/// The app of `talk(by)` as Ada's session runs it before it moves into a workspace, seeded with
/// its first scenario run as her, and its source.
fn talk_service(by: &str) -> (ResourceService, String) {
    let source = talk(by);
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(source.as_str(), TALK_IDS)]);
    let mut service = ResourceService::of_app("test.talk", ada.host, "ada");
    service.set_seed(seed_talk);
    (service, source)
}

fn seed_talk(host: &tilolang_tilo::host::Host) -> Result<(), String> {
    let package = host.package("test.talk").expect("the app is loaded");
    let scenario = package
        .meta
        .scenarios
        .first()
        .expect("the app has a scenario");
    host.root_of("test.talk")
        .map_err(|error| error.to_string())?;
    host.runtime()
        .invoke_action(
            &tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            (scenario.action.as_str(), vec![]),
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// What the talk of `source` says in `store`, as Ada's next session opens it: the app's service
/// moved into the same store, which holds the app's resources now, so it seeds nothing.
fn said_in(source: &str, store: &std::rc::Rc<dyn tilo_service::WorkspaceStore>) -> String {
    let (again, _) = Replica::new("ada", Workspace::new(), &[(source, TALK_IDS)]);
    let mut opened = ResourceService::of_app("test.talk", again.host, "ada");
    opened
        .keep_in_workspace(store)
        .expect("the workspace opens again");
    let host = opened.host();
    let said = host
        .package("test.talk")
        .and_then(|package| {
            package
                .meta
                .actions
                .iter()
                .find(|action| action.name == "said")
                .map(|action| action.id.clone())
        })
        .expect("the app's action that reads its lines");
    match host.runtime().invoke_action(
        &tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        (said.as_str(), vec![]),
    ) {
        Ok(tilolang_runtime::InvokeOutcome::Done(tilolang_runtime::Value::Text(said))) => said,
        other => panic!("the talk's lines are text: {other:?}"),
    }
}

/// [`Store`] over a device slow to answer, as the session's store is: every answer is kept by its
/// command, and a step asked again reads it there rather than asking the device again. From its
/// `nth` write on, it gives up on an answer: the workspace takes that write, and the pass goes on
/// without the answer, every command after it answered as on its way, until the device answers
/// again ([`Self::answers`]).
struct Slow {
    store: Store,
    kept: std::cell::RefCell<std::collections::HashMap<String, Vec<u8>>>,
    writes: std::cell::Cell<usize>,
    nth: usize,
    gave_up: std::cell::Cell<bool>,
}

impl Slow {
    fn new(nth: usize) -> Self {
        Self {
            store: Store::ada_alone(),
            kept: std::cell::RefCell::default(),
            writes: std::cell::Cell::new(0),
            nth,
            gave_up: std::cell::Cell::new(false),
        }
    }

    /// The device answers again, and the step asked again reads its answers.
    fn answers(&self) {
        self.gave_up.set(false);
    }

    fn on_its_way() -> Vec<u8> {
        serde_json::to_vec(&collab_types::store::wire::Reply::Pending).expect("a reply encodes")
    }
}

impl tilo_service::WorkspaceStore for Slow {
    fn command(&self, app: &str, command: &[u8]) -> Result<Vec<u8>, String> {
        let key = format!("{app}\u{0}{}", String::from_utf8_lossy(command));
        if let Some(kept) = self.kept.borrow().get(&key) {
            return Ok(kept.clone());
        }
        if self.gave_up.get() {
            return Ok(Self::on_its_way());
        }
        let parsed: collab_types::store::wire::Command =
            serde_json::from_slice(command).map_err(|error| error.to_string())?;
        let writes = matches!(
            parsed,
            collab_types::store::wire::Command::Put { .. }
                | collab_types::store::wire::Command::Edit { .. }
                | collab_types::store::wire::Command::Remove { .. }
                | collab_types::store::wire::Command::Batch(_)
        );
        let answer = self.store.command(app, command)?;
        self.kept.borrow_mut().insert(key, answer.clone());
        if writes {
            self.writes.set(self.writes.get().saturating_add(1));
            if self.writes.get() == self.nth {
                self.gave_up.set(true);
                return Ok(Self::on_its_way());
            }
        }
        Ok(answer)
    }

    fn access(&self) -> Option<tilo_action_policy::MemberAccess> {
        self.store.access()
    }

    fn moved(&self) {
        self.kept.borrow_mut().clear();
    }
}

/// A move whose pass went on without the workspace's answer to one of the seed's writes is asked
/// again, and its seed ends whole, each line once: what the workspace took before the pass gave
/// up is the same resources the move writes again, never a part that reads as the workspace
/// holding the app already, and never copies beside it. Whichever write the pass gave up on.
#[test]
fn a_seed_asked_again_after_a_pass_went_on_without_its_answer_lands_whole_and_once() {
    let mut interrupted = 0;
    for nth in 1..=8 {
        let (mut service, source) = talk_service("ada");
        let slow = std::rc::Rc::new(Slow::new(nth));
        let store: std::rc::Rc<dyn tilo_service::WorkspaceStore> = slow.clone();
        let mut passes = 0;
        loop {
            passes += 1;
            assert!(
                passes <= 3,
                "the move ends once the device answers (write {nth})"
            );
            match service.keep_in_workspace(&store) {
                Ok(_) => break,
                Err(error) => {
                    assert!(
                        tilolang_tilo::runtime::store::not_answered(&error),
                        "a pass that went on without an answer waits for it, never refused \
                         (write {nth}): {error}"
                    );
                    interrupted += 1;
                    slow.answers();
                }
            }
        }
        // The workspace moved on: what is read of it now is what it holds.
        store.moved();
        assert_eq!(
            said_in(&source, &store),
            "Morning, from me | Morning, from someone else | Anyone there?",
            "the seed landed whole and once when the pass gave up on its write {nth}"
        );
    }
    assert!(
        interrupted >= 2,
        "passes went on without the answers to several of the seed's writes: {interrupted}"
    );
}

/// A seed into a person's workspace does only what they do: a step it takes as someone who is
/// not in the workspace is refused in the words of why, and the steps the person took before it
/// stand in the workspace.
#[test]
fn a_seed_step_as_someone_outside_the_workspace_is_refused_and_ones_own_steps_land() {
    let (refused, said) = seed_as_ada(
        "Mia",
        tilo_action_policy::WorkspacePolicy::new("workspace", "ada"),
    );
    let refused = refused.expect_err("the seed's step taken as someone else is refused");
    assert!(
        refused.starts_with("the scenario stopped at a step it may not take here: "),
        "the seed answers that it stopped there, apart from a failure: {refused}"
    );
    assert!(
        refused.contains("can't write as Mia: Mia is not in this workspace"),
        "the refusal names the step, who it was to run as, and why: {refused}"
    );
    assert_eq!(
        said, "Morning, from me",
        "Ada's own step landed, and nothing after the refusal"
    );
}

/// Naming another member is no better: a seed may not record Bo's words when Bo didn't write
/// them.
#[test]
fn a_seed_step_as_another_member_is_refused_as_not_being_them() {
    let mut policy = tilo_action_policy::WorkspacePolicy::new("workspace", "ada");
    policy
        .members
        .insert("bo".to_owned(), tilo_action_policy::Role::Editor.into());
    let (refused, said) = seed_as_ada("bo", policy);
    let refused = refused.expect_err("the seed's step taken as someone else is refused");
    assert!(
        refused.starts_with("the scenario stopped at a step it may not take here: "),
        "the seed answers that it stopped there, apart from a failure: {refused}"
    );
    assert!(
        refused.contains("can't write as ")
            && refused.contains("is not you, so this can't be done as them"),
        "a member who isn't the person running the seed is refused as not being them: {refused}"
    );
    assert_eq!(
        said, "Morning, from me",
        "Ada's own step landed, and nothing after the refusal"
    );
}

/// The app whose action hands an effect to its outside service, and the service's name.
const OUTSIDE: &str = "test.outside";

/// The outside service a moved app still reaches, over the connection it was handed before the
/// move: a service reaches no network of its own, so the connection is the only way out.
#[cfg(unix)]
mod outside {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, OnceLock};

    use tilo_service::Service as _;
    use tilolang_tilo::origin::{Origin, OriginCx, Polled};
    use tilolang_tilo::runtime::Delivery;

    use super::{OUTSIDE, Replica, ResourceService, Store, Workspace};

    const SOURCE: (&str, &str) = (
        r#"app test.outside "Outside"

type Item {
    key: Text merge register
}

root Item

default view item_page for Item

view item_page(d: Item) {
    ui.Text(d.key)
}

action ask(d: Item) {
    outside("post", "ada")
}
"#,
        "",
    );

    /// The capability the app hands outside: one the platform declares, which this test's origin
    /// takes instead of the development log's sink.
    const CAPABILITY: &str = "post";

    /// What the test origin was handed: the capability, and what it was asked for.
    type Handed = Arc<Mutex<Vec<(String, serde_json::Value)>>>;

    /// The one recorder this test's origin writes to.
    fn handed() -> &'static Handed {
        static HANDED: OnceLock<Handed> = OnceLock::new();
        HANDED.get_or_init(Handed::default)
    }

    /// The origin "test", reached over a connection this test hands the service: it holds what the
    /// app handed it outside, and asks nothing back.
    struct TestOrigin;

    impl Origin for TestOrigin {
        fn name(&self) -> &'static str {
            "test"
        }

        fn serves(&self, capability: &str) -> bool {
            capability == CAPABILITY
        }

        fn due(&self) -> bool {
            false
        }

        fn poll(&mut self, _cx: &OriginCx<'_>) -> Polled {
            Polled::default()
        }

        fn deliver(&mut self, capability: &str, payload: &serde_json::Value) -> Delivery {
            handed()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((capability.to_owned(), payload.clone()));
            Delivery::Pending
        }
    }

    /// The client a crate registers for the origin "test"
    /// ([`tilolang_tilo::origin::register_remote`]).
    const TEST_CLIENT: &tilolang_tilo::origin::Remote = &|_stream, _wake| {
        Ok(Rc::new(RefCell::new(TestOrigin)) as tilolang_tilo::origin::SharedOrigin)
    };

    /// A service moved into the workspace's store keeps the connection it reached its outside
    /// service over: what its app's actions hand outside still goes there, so the service's answer
    /// reaches the record the app keeps in the workspace.
    #[test]
    fn a_service_moved_into_the_workspace_still_hands_its_outside_effects_to_its_origin() {
        tilolang_tilo::origin::register_remote("test", TEST_CLIENT);
        let (ada, _) = Replica::new("ada", Workspace::new(), &[SOURCE]);
        let mut service = ResourceService::of_app(OUTSIDE, ada.host, "ada");
        // The service reaches its outside service over a connection of its own, as the session
        // hands it one: the far end is this test's origin.
        let (_ours, theirs) = tilo_socket::pair().expect("a socket pair");
        service
            .connect_origin("test", theirs.into())
            .expect("the origin is reached");
        let store: Rc<dyn tilo_service::WorkspaceStore> = Rc::new(Store::ada_alone());
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the app's resources");
        let package = service
            .host()
            .package(OUTSIDE)
            .expect("the app is loaded over the workspace");
        let action = package
            .meta
            .actions
            .iter()
            .find(|action| action.name == "ask")
            .expect("the app's action")
            .id
            .clone();
        let actor =
            tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"));
        let root = service.host().root_of(OUTSIDE).expect("the app's root");
        service
            .host()
            .runtime()
            .invoke_action(
                &actor,
                (
                    action.as_str(),
                    vec![tilolang_runtime::Value::resource(&root)],
                ),
            )
            .expect("the action runs");
        // An effect is marked as handed over before it goes, so it takes two passes to be handed
        // to the origin.
        service.poll();
        service.poll();
        let handed = handed()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert!(
            handed
                .iter()
                .any(|(capability, payload)| capability == CAPABILITY
                    && payload == &serde_json::json!("ada")),
            "the moved service handed its outside effect to its origin: {handed:?}"
        );
    }
}

/// A seed whose every step is the person's own runs whole: each of their lines is in the
/// workspace, in order.
#[test]
fn a_seed_taken_wholly_as_the_person_lands_whole() {
    let (kept, said) = seed_as_ada(
        "ada",
        tilo_action_policy::WorkspacePolicy::new("workspace", "ada"),
    );
    kept.expect("the workspace takes a seed of the person's own steps");
    assert_eq!(
        said, "Morning, from me | Morning, from someone else | Anyone there?",
        "every step of the person's own landed"
    );
}

/// Ada's session moving into Bo's workspace, which she joined as an editor, seeds nothing there:
/// a development session's sample data is for the person's own workspace, and Bo's holds only
/// what its members wrote, however many of Ada's devices join it.
#[test]
fn a_seed_fills_no_workspace_the_person_joined() {
    let mut policy = tilo_action_policy::WorkspacePolicy::new("workspace", "bo");
    policy
        .members
        .insert("ada".to_owned(), tilo_action_policy::Role::Editor.into());
    let (kept, said) = seed_as_ada("ada", policy);
    kept.expect("the app moves into the workspace Ada joined");
    assert_eq!(
        said, "",
        "nothing of the seed was written into Bo's workspace"
    );
}

/// A seed that began in Ada's own workspace, whose pass went on without its answer, is no seed of
/// the next workspace the move is asked into: shown Bo's, which she joined, before her own
/// answered, the move writes nothing of the seed there.
#[test]
fn a_seed_begun_in_one_workspace_fills_no_other_the_move_is_asked_into() {
    let (mut service, source) = talk_service("ada");
    let own: std::rc::Rc<dyn tilo_service::WorkspaceStore> = std::rc::Rc::new(Slow::new(1));
    let began = service
        .keep_in_workspace(&own)
        .expect_err("the seed's first write is on its way");
    assert!(
        tilolang_tilo::runtime::store::not_answered(&began),
        "the move waits for her workspace's answer: {began}"
    );
    let mut policy = tilo_action_policy::WorkspacePolicy::new("workspace", "bo");
    policy
        .members
        .insert("ada".to_owned(), tilo_action_policy::Role::Editor.into());
    let bos: std::rc::Rc<dyn tilo_service::WorkspaceStore> =
        std::rc::Rc::new(Store::governed(policy));
    service
        .keep_in_workspace(&bos)
        .expect("the app moves into the workspace Ada joined");
    assert_eq!(
        said_in(&source, &bos),
        "",
        "nothing of the seed begun in her own workspace was written into Bo's"
    );
}

/// [`Store`], counting the commands it is asked.
struct Counting(Store, std::cell::Cell<usize>);

impl tilo_service::WorkspaceStore for Counting {
    fn command(&self, app: &str, command: &[u8]) -> Result<Vec<u8>, String> {
        self.1.set(self.1.get().saturating_add(1));
        self.0.command(app, command)
    }

    fn access(&self) -> Option<tilo_action_policy::MemberAccess> {
        self.0.access()
    }
}

/// A device that shows no notice: what the service tells it is dropped.
struct Unshown;

impl tilo_service::notice::Notices for Unshown {
    fn show(&self, _: &tilo_service::notice::Notice) {}

    fn withdraw(&self, _: &str) {}

    fn take_closed(&self) -> Vec<(String, tilo_service::notice::Closed)> {
        Vec::new()
    }
}

/// A service kept in the workspace asks the workspace nothing on a poll while nothing moved:
/// the notices it tells its person stand as it read them until the session tells it which
/// records moved, and then it reads again.
#[test]
fn an_idle_service_asks_the_workspace_nothing_until_a_record_moves() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[SOURCE]);
    let mut service = ResourceService::of_app(APP, ada.host, "ada");
    service.set_tell(Unshown);
    let counting = std::rc::Rc::new(Counting(Store::ada_alone(), std::cell::Cell::new(0)));
    let store: std::rc::Rc<dyn tilo_service::WorkspaceStore> = counting.clone();
    service
        .keep_in_workspace(&store)
        .expect("the workspace takes the app's resources");
    // The first looks read what the service follows.
    let _ = service.poll();
    let _ = service.poll();
    let settled = counting.1.get();
    for _ in 0..5 {
        let _ = service.poll();
    }
    assert_eq!(
        counting.1.get(),
        settled,
        "idle polls ask the workspace nothing"
    );
    service.records_moved(&std::collections::BTreeSet::from([String::new()]));
    let _ = service.poll();
    assert!(counting.1.get() > settled, "a moved record is read again");
}

/// [`Store`] over a device that, while it holds, has not answered: every command is answered as on
/// its way, and nothing is asked of the workspace.
pub(crate) struct Holding(pub(crate) Store, pub(crate) std::cell::Cell<bool>);

impl tilo_service::WorkspaceStore for Holding {
    fn command(&self, app: &str, command: &[u8]) -> Result<Vec<u8>, String> {
        if self.1.get() {
            return Ok(Slow::on_its_way());
        }
        self.0.command(app, command)
    }

    fn access(&self) -> Option<tilo_action_policy::MemberAccess> {
        self.0.access()
    }
}

/// The lines the talk's service publishes as resources of its root.
fn published_lines(service: &ResourceService) -> usize {
    service
        .resources()
        .iter()
        .flat_map(|resource| resource.children.iter())
        .filter(|child| child.kind == "tl.test.talk.Line")
        .count()
}

/// Hold the workspace's first publication read after its last accepted write.
fn delayed_listing() -> (ResourceService, String, std::rc::Rc<Holding>) {
    let (mut service, source) = talk_service("ada");
    seed_talk(service.host()).expect("the local scenario");
    let _ = service.poll();
    let holding = std::rc::Rc::new(Holding(Store::ada_alone(), std::cell::Cell::new(false)));
    let weak = std::rc::Rc::downgrade(&holding);
    service.set_seed(move |host| {
        seed_talk(host)?;
        weak.upgrade()
            .expect("the fixture still holds its store")
            .1
            .set(true);
        Ok(())
    });
    (service, source, holding)
}

/// The seed landed, but the workspace has not answered the first publication read yet.
/// The session must still list its local lines until the workspace can take their place.
#[test]
fn the_first_workspace_listing_waits_without_hiding_the_local_lines() {
    let (mut service, source, holding) = delayed_listing();
    let store: std::rc::Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
    let lines = |service: &ResourceService| {
        service
            .resources()
            .into_iter()
            .flat_map(|root| root.children)
            .filter(|child| child.kind == "tl.test.talk.Line")
            .map(|child| (child.id, child.label))
            .collect::<Vec<_>>()
    };
    let before = lines(&service);
    assert_eq!(before.len(), 3);
    let moving = service.keep_in_workspace(&store);
    assert_eq!(
        lines(&service),
        before,
        "the pending publication hid the seed"
    );
    assert!(moving.is_err_and(|why| tilolang_tilo::runtime::store::not_answered(&why)));
    holding.1.set(false);
    service.set_seed(|_| panic!("a pending publication never repeats a completed seed"));
    assert_eq!(service.keep_in_workspace(&store), Ok(true));
    let after = lines(&service);
    assert_eq!(after.len(), 3);
    assert_eq!(
        said_in(&source, &store),
        "Morning, from me | Morning, from someone else | Anyone there?"
    );
    let (mut reopened, _) = talk_service("ada");
    assert_eq!(reopened.keep_in_workspace(&store), Ok(true));
    assert_eq!(
        lines(&reopened),
        after,
        "the persisted lines keep their ids"
    );
}

/// A pending first listing is never a route to write into a departing host or to carry
/// its sample into a different session or workspace.
#[test]
fn a_pending_seed_is_read_only_and_belongs_only_to_its_owner_and_store() {
    let (mut service, source, own) = delayed_listing();
    let store: std::rc::Rc<dyn tilo_service::WorkspaceStore> = own.clone();
    let pending = service.keep_in_workspace(&store);
    assert!(pending.is_err_and(|why| tilolang_runtime::store::not_answered(&why)));
    assert_eq!(published_lines(&service), 3);
    let talk = "tl:test.talk:root-tlktalk1";
    let args = serde_json::json!({"said":"A late line"});
    assert!(matches!(
        service.invoke(talk, "write", args.as_object().expect("arguments")),
        Err(tilo_actions::ApiError::Unavailable { code, .. }) if code == tilo_actions::api::NOT_READY
    ));
    service.own_person("bo", &[]);
    assert_eq!(published_lines(&service), 0);
    assert!(service.read(talk).is_none());
    service.own_person("ada", &[]);
    assert_eq!(published_lines(&service), 0);
    let mut policy = tilo_action_policy::WorkspacePolicy::new("other", "bo");
    policy
        .members
        .insert("ada".to_owned(), tilo_action_policy::Role::Editor.into());
    let other: std::rc::Rc<dyn tilo_service::WorkspaceStore> =
        std::rc::Rc::new(Store::governed(policy));
    assert_eq!(service.keep_in_workspace(&other), Ok(true));
    own.1.set(false);
    service.store_answered("test.talk");
    let _ = service.poll();
    assert_eq!(published_lines(&service), 0);
    assert_eq!(said_in(&source, &other), "");
    assert_eq!(
        said_in(&source, &store),
        "Morning, from me | Morning, from someone else | Anyone there?"
    );
}

/// Losing the store without a record change also withdraws the cached session list.
#[test]
fn a_lost_store_withdraws_the_pending_seed_from_the_catalogue() {
    let (service, _, holding) = delayed_listing();
    let store: std::rc::Rc<dyn tilo_service::WorkspaceStore> = holding;
    let mut services = tilo_service::Services::default();
    services.add(Box::new(service));
    let pending = services.keep_in_workspace(&store);
    assert!(pending.is_err_and(|why| tilolang_runtime::store::not_answered(&why)));
    let count = |services: &tilo_service::Services| {
        services
            .resources()
            .into_iter()
            .flat_map(|root| root.children)
            .filter(|child| child.kind == "tl.test.talk.Line")
            .count()
    };
    assert_eq!(count(&services), 3);
    drop(store);
    assert!(services.poll());
    assert_eq!(count(&services), 0);
    assert!(!services.poll());
}

/// The store answers what kind a record is before it answers the read of its fields.
struct DelayedFields {
    store: Store,
    waiting: std::cell::Cell<bool>,
    withdrawn: std::cell::Cell<bool>,
}

impl tilo_service::WorkspaceStore for DelayedFields {
    fn command(&self, app: &str, command: &[u8]) -> Result<Vec<u8>, String> {
        use collab_types::store::wire::Command;
        if self.waiting.get()
            && !matches!(serde_json::from_slice(command), Ok(Command::KindOf { .. }))
        {
            return Ok(Slow::on_its_way());
        }
        self.store.command(app, command)
    }

    fn access(&self) -> Option<tilo_action_policy::MemberAccess> {
        if self.withdrawn.get() {
            None
        } else {
            self.store.access()
        }
    }
}

/// A queued notification of the seed's own write can arrive after the initial handoff.
#[test]
fn a_pending_refresh_of_the_seeded_root_never_publishes_an_empty_collection() {
    let (mut service, _) = talk_service("ada");
    let holding = std::rc::Rc::new(DelayedFields {
        store: Store::ada_alone(),
        waiting: std::cell::Cell::new(false),
        withdrawn: std::cell::Cell::new(false),
    });
    let store: std::rc::Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
    assert_eq!(service.keep_in_workspace(&store), Ok(true));
    assert_eq!(published_lines(&service), 3);
    let talk = service.host().root_of("test.talk").expect("the talk");
    holding.waiting.set(true);
    service.records_moved(&std::collections::BTreeSet::from([talk.id_string()]));
    let _ = service.poll();
    assert_eq!(published_lines(&service), 3, "the root is still being read");
    holding.withdrawn.set(true);
    service.store_answered("test.talk");
    let _ = service.poll();
    assert_eq!(
        published_lines(&service),
        0,
        "no stale listing after withdrawal"
    );
    holding.withdrawn.set(false);
    holding.waiting.set(false);
    service.store_answered("test.talk");
    let _ = service.poll();
    assert_eq!(published_lines(&service), 3);
}

/// A line another device wrote, which the store had not answered the service's read of when it
/// was told the record moved, is published once the store answers: the store answering is the
/// service's word to read again what it had not answered, with no record moving for it. A read
/// of the record says what the answer holds, and what the service publishes says it too.
#[test]
fn what_the_store_had_not_answered_is_published_once_it_answers() {
    let holding = std::rc::Rc::new(Holding(Store::ada_alone(), std::cell::Cell::new(false)));
    let store: std::rc::Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
    let source = talk("ada");
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(source.as_str(), TALK_IDS)]);
    let mut service = ResourceService::of_app("test.talk", ada.host, "ada");
    service
        .keep_in_workspace(&store)
        .expect("the workspace takes the app's resources");
    let _ = service.poll();
    assert_eq!(published_lines(&service), 0, "the talk holds no line yet");

    // Ada's other device writes a line, and this one is told the talk's record moved while its
    // store has not answered.
    let (other, _) = Replica::new("ada", Workspace::new(), &[(source.as_str(), TALK_IDS)]);
    let mut writer = ResourceService::of_app("test.talk", other.host, "ada");
    writer
        .keep_in_workspace(&store)
        .expect("the other device opens the workspace");
    let write = writer
        .host()
        .package("test.talk")
        .and_then(|package| {
            package
                .meta
                .actions
                .iter()
                .find(|action| action.name == "write")
                .map(|action| action.id.clone())
        })
        .expect("the app's write");
    let talk = writer.host().root_of("test.talk").expect("the talk");
    writer
        .host()
        .runtime()
        .invoke_action(
            &tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            (
                write.as_str(),
                vec![
                    tilolang_runtime::Value::resource(&talk),
                    tilolang_runtime::Value::Text("Morning".to_owned()),
                ],
            ),
        )
        .expect("the other device writes a line");
    holding.1.set(true);
    service.records_moved(&std::collections::BTreeSet::from([String::new()]));
    let _ = service.poll();
    assert_eq!(
        published_lines(&service),
        0,
        "nothing is published of a read on its way"
    );

    // The store answers.
    holding.1.set(false);
    service.store_answered("test.talk");
    let _ = service.poll();
    assert_eq!(
        published_lines(&service),
        1,
        "the line the store answered with is published"
    );
}
