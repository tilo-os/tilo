use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tilo_actions::{ApiError, ResourceSpec};
use tilo_resource::Effect;

use crate::lines::{self, Event, Remote, Request};
use crate::{Service, Services, Started, Worker, decode, offer, reading, unavailable};

/// A lamp's switch: the smallest service there is.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "test.lamp", catalogue = "tests/locales")]
enum Lamp {
    /// Turn the lamp on or off.
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    SetOn {
        #[param("Whether it is on")]
        on: bool,
    },
    /// Dim the lamp.
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Dim,
    /// Smash the lamp.
    #[effect(kind = "outside")]
    #[effect(own_device, destructive)]
    Smash,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct LampState {
    on: bool,
    dimmable: bool,
}

/// The lamp's device: records what it was told.
#[derive(Default)]
struct Bulb {
    told: Mutex<Vec<bool>>,
}

fn publish(readings: &BTreeMap<String, Value>) -> Vec<ResourceSpec> {
    let state: LampState = readings
        .get("lamp")
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default();
    vec![published(&state)]
}

fn published(state: &LampState) -> ResourceSpec {
    let mut resource = offer::<Lamp>(ResourceSpec::new("lamp", "test.lamp", "Lamp"));
    if !state.dimmable {
        unavailable(
            &mut resource,
            "dim",
            "not_dimmable",
            "This lamp does not dim",
        );
    }
    resource
}

struct LampService {
    state: LampState,
    worker: Worker<Bulb, bool>,
    bulb: Arc<Bulb>,
}

impl LampService {
    fn new() -> Self {
        let bulb = Arc::new(Bulb::default());
        Self {
            state: LampState::default(),
            worker: Worker::spawn("test-lamp", Arc::clone(&bulb), None).expect("worker"),
            bulb,
        }
    }
}

impl Service for LampService {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![published(&self.state)]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == "lamp").then(|| reading(&self.state))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        match decode::<Lamp>(&self.resources(), resource, action, arguments)? {
            Lamp::SetOn { on } => {
                self.worker.run(move |bulb: &Bulb| {
                    bulb.told.lock().expect("told").push(on);
                    on
                });
                Ok(Started::Accepted)
            }
            Lamp::Dim | Lamp::Smash => Ok(Started::Done(tilo_actions::ActionOutput::default())),
        }
    }

    fn poll(&mut self) -> bool {
        let landed = self.worker.landed();
        let changed = !landed.is_empty();
        if let Some(on) = landed.last() {
            self.state.on = *on;
        }
        changed
    }

    fn settle(&mut self) {
        if let Some(on) = self.worker.settle().last() {
            self.state.on = *on;
        }
    }
}

fn arguments(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// An action runs on the worker and its result lands in the reading the
/// service publishes; the action API checks the arguments before anything
/// runs, a device's refusal is published with why, and a destructive action
/// waits for the person.
#[test]
fn an_action_runs_and_is_refused_before_anything_happens() {
    let mut services = Services::default();
    let lamp = LampService::new();
    let bulb = Arc::clone(&lamp.bulb);
    services.add(Box::new(lamp));
    assert!(
        services
            .resources()
            .iter()
            .any(|resource| resource.actions.iter().any(|spec| spec.id == "set-on"))
    );
    let started = services
        .invoke("lamp", "set-on", &arguments(json!({"on": true})))
        .expect("the lamp publishes it")
        .expect("taken");
    assert_eq!(started, Started::Accepted);
    services.settle();
    assert_eq!(
        services.read("lamp"),
        Some(json!({"on": true, "dimmable": false}))
    );
    assert_eq!(*bulb.told.lock().expect("told"), [true]);

    let refused = services
        .invoke("lamp", "set-on", &arguments(json!({"on": "bright"})))
        .expect("the lamp publishes it");
    assert!(
        matches!(refused, Err(ApiError::InvalidArguments(_))),
        "{refused:?}"
    );
    assert!(services.invoke("lamp", "explode", &Map::new()).is_none());
    assert_eq!(
        bulb.told.lock().expect("told").len(),
        1,
        "nothing invalid ran"
    );

    let refused = services
        .invoke("lamp", "dim", &Map::new())
        .expect("the lamp publishes it");
    assert!(
        matches!(&refused, Err(ApiError::Unavailable { code, .. }) if code == "not_dimmable"),
        "{refused:?}"
    );

    assert_eq!(
        services.invoke("lamp", "smash", &Map::new()),
        Some(Err(ApiError::ConfirmationRequired))
    );
}

/// A service in another process is the same service: its readings arrive
/// as lines, the session checks invocations against specs built from them,
/// and what it writes is carried out there.
#[test]
fn a_service_over_lines_is_the_same_service() {
    let (sender, incoming, _wake) = lines::incoming();
    let mut service = LampService::new();
    let bulb = Arc::clone(&service.bulb);
    let requests = Arc::new(Mutex::new(Vec::<u8>::new()));

    // The session's first view: what the service wrote on start.
    let mut first = Vec::new();
    sender.send(lines::Incoming::Closed).expect("send");
    lines::serve(&mut service, &incoming, &mut first).expect("serve");
    let (events, received) = std::sync::mpsc::channel();
    for line in String::from_utf8(first).expect("utf-8").lines() {
        events
            .send(serde_json::from_str::<Event>(line).expect("an event"))
            .expect("send");
    }
    let mut remote = Remote::new(publish, received, Box::new(Shared(Arc::clone(&requests))));
    remote.wait_for_readings();
    assert_eq!(
        remote.read("lamp"),
        Some(json!({"on": false, "dimmable": false}))
    );

    assert!(
        remote.invoke("lamp", "dim", &Map::new()).is_err(),
        "unavailable here too"
    );
    assert_eq!(
        remote.invoke("lamp", "set-on", &arguments(json!({"on": true}))),
        Ok(Started::Accepted)
    );
    let written = String::from_utf8(requests.lock().expect("requests").clone()).expect("utf-8");
    assert_eq!(
        written.lines().count(),
        1,
        "only the valid invocation went out"
    );
    let request: Request = serde_json::from_str(written.trim()).expect("a request");

    // The service carries it out and writes the reading that changed.
    let (sender, incoming, _wake) = lines::incoming();
    sender
        .send(lines::Incoming::Line(
            serde_json::to_string(&request).expect("line"),
        ))
        .expect("send");
    sender.send(lines::Incoming::Closed).expect("send");
    service.settle();
    let mut out = Vec::new();
    lines::serve(&mut service, &incoming, &mut out).expect("serve");
    service.settle();
    assert_eq!(*bulb.told.lock().expect("told"), [true]);
}

struct Shared(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("shared").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A service in a child process: started, read once it wrote its first
/// readings, and stopped by closing its input when dropped.
#[test]
fn a_child_process_is_a_service() {
    let mut command = std::process::Command::new("sh");
    command.args([
        "-c",
        r#"echo '{"reading":{"resource":"lamp","value":{"on":true,"dimmable":true}}}'; cat > /dev/null"#,
    ]);
    let mut process = lines::Process::spawn(command, publish, None).expect("spawned");
    assert_eq!(
        process.read("lamp"),
        Some(json!({"on": true, "dimmable": true}))
    );
    assert_eq!(
        process.invoke("lamp", "dim", &Map::new()),
        Ok(Started::Accepted)
    );
    drop(process);
}

/// A service child that ends after it ran a while is started again from the
/// same command, and its readings are the new child's; one that ends as it
/// starts is not started in a loop.
#[test]
fn a_child_process_that_ends_is_started_again() {
    let dir = std::env::temp_dir().join(format!("tilo-service-again-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let starts = dir.join("starts");
    let mut command = std::process::Command::new("sh");
    // The first child reads its one reading and ends after the time a crash would come; the
    // second stays.
    command.arg("-c").arg(format!(
        r#"n=$(($(cat {starts} 2>/dev/null || echo 0) + 1)); echo $n > {starts}
echo "{{\"reading\":{{\"resource\":\"lamp\",\"value\":{{\"on\":true,\"start\":$n}}}}}}"
if [ $n = 1 ]; then sleep 1.5; exit 1; fi
cat > /dev/null"#,
        starts = starts.display()
    ));
    let mut process = lines::Process::spawn(command, publish, None).expect("spawned");
    assert_eq!(process.read("lamp"), Some(json!({"on": true, "start": 1})));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while process.read("lamp") != Some(json!({"on": true, "start": 2})) {
        assert!(
            std::time::Instant::now() < deadline,
            "the child was not started again"
        );
        process.poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    drop(process);

    // A child that ends at once is given up on.
    let mut command = std::process::Command::new("sh");
    command.args([
        "-c",
        r#"echo '{"reading":{"resource":"lamp","value":{"on":false}}}'"#,
    ]);
    let mut process = lines::Process::spawn(command, publish, None).expect("spawned");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        process.poll();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(process.read("lamp"), Some(json!({"on": false})));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A service whose one child row says what it may do now.
struct RowService;

impl Service for RowService {
    fn resources(&self) -> Vec<ResourceSpec> {
        let mut root = offer::<Lamp>(ResourceSpec::new("lamp", "test.lamp", "Lamp"));
        root.children.push(offer::<Lamp>(ResourceSpec::new(
            "lamp:child",
            "test.lamp",
            "Child",
        )));
        vec![root]
    }

    fn read(&self, _resource: &str) -> Option<Value> {
        None
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        _arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        Err(ApiError::Unknown(tilo_actions::ActionAddress::new(
            resource, action,
        )))
    }

    fn row_status(&self, row: &str) -> Vec<tilo_actions::RowStatus> {
        (row == "lamp:child")
            .then(|| tilo_actions::RowStatus {
                action: "dim".to_owned(),
                availability: tilo_actions::Availability::Unavailable {
                    code: "foreign".to_owned(),
                    reason: "this one is not yours to dim".to_owned(),
                },
            })
            .into_iter()
            .collect()
    }
}

/// What a service says of one row reaches the catalogue the palette, agents
/// and scripts read, without it building a refused spec itself.
#[test]
fn a_services_row_status_reaches_its_published_tree() {
    let mut services = Services::default();
    services.add(Box::new(RowService));
    let published = services.resources();
    let child = published[0]
        .children
        .iter()
        .find(|child| child.id.as_str() == "lamp:child")
        .expect("the child is published");
    let dim = child
        .actions
        .iter()
        .find(|action| action.id == "dim")
        .expect("the child offers dim");
    assert_eq!(
        dim.contract.availability,
        tilo_actions::Availability::Unavailable {
            code: "foreign".to_owned(),
            reason: "this one is not yours to dim".to_owned(),
        }
    );
    let root = &published[0];
    assert!(
        root.actions
            .iter()
            .all(|action| action.contract.availability.is_available()),
        "a row's status never reaches the resource above it"
    );
}

/// A service that counts how often it is listed, and reports a change on its next poll once
/// told to.
struct Counted {
    id: &'static str,
    listed: Arc<std::sync::atomic::AtomicUsize>,
    moves: Arc<std::sync::atomic::AtomicBool>,
}

impl Service for Counted {
    fn resources(&self) -> Vec<ResourceSpec> {
        self.listed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        vec![ResourceSpec::new(self.id, "test.counted", self.id)]
    }

    fn read(&self, _resource: &str) -> Option<Value> {
        None
    }

    fn invoke(
        &mut self,
        _resource: &str,
        _action: &str,
        _arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    fn poll(&mut self) -> bool {
        self.moves.swap(false, std::sync::atomic::Ordering::Relaxed)
    }
}

/// A reading that lands on one service moves the catalogue's revision and lists that service
/// again, and no other: the session reads the catalogue whenever its revision moves, and one busy
/// service must not cost every other service's list each time.
#[test]
fn a_reading_lists_again_only_the_service_it_landed_on() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let (busy, still) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let moves = Arc::new(AtomicBool::new(false));
    let mut services = Services::default();
    services.add(Box::new(Counted {
        id: "busy",
        listed: Arc::clone(&busy),
        moves: Arc::clone(&moves),
    }));
    services.add(Box::new(Counted {
        id: "still",
        listed: Arc::clone(&still),
        moves: Arc::new(AtomicBool::new(false)),
    }));
    // What is published, by the resources' ids and labels.
    let published = |services: &Services| -> Vec<(String, String)> {
        services
            .resources()
            .into_iter()
            .map(|resource| (resource.id.0, resource.label))
            .collect()
    };
    // Each service's list's stamp, by its place: what a reader keeps its own rows by.
    let stamps = |services: &Services| -> Vec<u64> {
        let mut stamps = Vec::new();
        services.each_listed(&mut |at, stamp, _| {
            assert_eq!(
                at,
                stamps.len(),
                "the services come in the order they were added"
            );
            stamps.push(stamp);
        });
        stamps
    };
    let first = published(&services);
    assert_eq!(
        (busy.load(Ordering::Relaxed), still.load(Ordering::Relaxed)),
        (1, 1),
        "the first read lists each service once"
    );
    let listed = stamps(&services);
    assert_ne!(listed[0], listed[1], "each list has a stamp of its own");

    let before = services.revision();
    assert!(!services.poll(), "nothing landed");
    assert_eq!(
        services.revision(),
        before,
        "a poll that took nothing in moves nothing"
    );
    assert_eq!(published(&services), first, "what is published stands");
    assert_eq!(
        still.load(Ordering::Relaxed),
        1,
        "an unmoved catalogue is read from what was listed"
    );

    moves.store(true, Ordering::Relaxed);
    assert!(services.poll(), "the busy service took a reading in");
    assert_ne!(
        services.revision(),
        before,
        "a reading moves the catalogue's revision"
    );
    assert_eq!(
        published(&services),
        first,
        "the same resources are published"
    );
    assert_eq!(
        (busy.load(Ordering::Relaxed), still.load(Ordering::Relaxed)),
        (2, 1),
        "only the service the reading landed on is listed again"
    );
    let relisted = stamps(&services);
    assert_ne!(
        relisted[0], listed[0],
        "the busy service's list is a new one"
    );
    assert_eq!(
        relisted[1], listed[1],
        "the still service's list is the one it had"
    );

    services.settle();
    let _ = services.resources();
    assert_eq!(
        (busy.load(Ordering::Relaxed), still.load(Ordering::Relaxed)),
        (3, 2),
        "a settle, which may change every service, lists each again"
    );
}

/// A service that records the acting of each call it is asked in, so a test reads who a call
/// was decided as.
#[derive(Default)]
struct Watched {
    actor: Mutex<Option<tilo_actions::Acting>>,
    person: String,
}

impl Service for Watched {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<Lamp>(ResourceSpec::new(
            "lamp",
            "test.lamp",
            "Lamp",
        ))]
    }

    fn read(&self, _resource: &str) -> Option<Value> {
        None
    }

    fn invoke(
        &mut self,
        _resource: &str,
        _action: &str,
        _arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        *self.actor.lock().expect("the actor") = None;
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    fn invoke_as(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        _resource: &str,
        _action: &str,
        _arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        *self.actor.lock().expect("the actor") = Some(invoker.acting.clone());
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    fn person_at_this_device(&self) -> Option<&str> {
        Some(&self.person)
    }
}

/// An app's call is the person at this device acting through it: the service sees the person,
/// whose reach stands, and the app it came through, which a service that narrows reads. An app
/// acting by itself would lose the person's reach, and an app the person would take for one.
#[test]
fn an_apps_call_is_the_person_acting_through_the_app() {
    let mut watched = Watched {
        person: "ada".to_owned(),
        ..Watched::default()
    };
    watched
        .invoke_for(
            "so.tilo.mail",
            "studio",
            "lamp",
            "set-on",
            &arguments(json!({ "on": true })),
        )
        .expect("the lamp answers");
    let acting = watched.actor.lock().expect("the actor").clone();
    let acting = acting.expect("the call is decided as someone");
    assert!(acting.is_person(), "the person acts through the app");
    assert_eq!(acting.person_id(), Some("ada"), "the person sitting here");
    assert_eq!(
        acting.app().map(ToString::to_string).as_deref(),
        Some("so.tilo.mail"),
        "through the app that asked"
    );

    // An empty app is the person on their own surface, as the shell's own presses are: the
    // service's own `invoke` answers it, and no app narrows what the person did there.
    watched
        .invoke_for("", "studio", "lamp", "set-on", &Map::new())
        .expect("the lamp answers");
    assert!(
        watched.actor.lock().expect("the actor").is_none(),
        "the person's own surface, not an app's"
    );
}
