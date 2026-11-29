//! The Background Task example (`examples/apps/background-task`): a prime count run as a job of
//! the app's own action, in batches, which a press or an agent starts and either can stop; the
//! limit it counts below is resource state every write of which is kept in range.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use tilolang_runtime::host_work::{EngineHost, JobHandlers};
use tilolang_runtime::{InvokeOutcome, RunOutcome, UiNode, Value, ViewInstance};
use tilolang_tilo::host::Host;

use crate::fixtures::{Replica, Workspace, action_id, bound_key, field_id, nodes, person, texts};

const SOURCE: &str = include_str!("../../../../examples/apps/background-task/app.tl");
const IDS: &str = include_str!("../../../../examples/apps/background-task/app.ids");
const APP: &str = "so.tilo.example.background-task";
const MAX_LIMIT: i64 = 50_000_000;

/// The whole number `n` as the window's number field holds it.
fn field(n: i64) -> f64 {
    f64::from(i32::try_from(n).expect("a limit the field holds"))
}

/// The device that records the count's jobs: each start answers a path of its own, and it keeps
/// the record of every job the app runs itself as the runtime tells it each move, answering
/// `engine.job` from it. The batches run in the app's runtime.
#[derive(Clone, Default)]
struct Device {
    started: Rc<Cell<u32>>,
    moves: Rc<RefCell<Vec<(String, serde_json::Value)>>>,
}

impl EngineHost for Device {
    fn call(&self, app: &str, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("`{op}` is no op this device runs for {app}"))
    }

    fn start(
        &self,
        _app: &str,
        _op: &str,
        _input: &str,
        handlers: &JobHandlers,
    ) -> Result<String, String> {
        if handlers.step.is_none() {
            return Err("the count's work is the app's own action".to_owned());
        }
        self.started.set(self.started.get().saturating_add(1));
        Ok(format!("devices/here/jobs/count-{}", self.started.get()))
    }

    fn job(&self, path: &str) -> Result<Option<serde_json::Value>, String> {
        Ok(self
            .moves
            .borrow()
            .iter()
            .rev()
            .find(|(moved, _)| moved == path)
            .map(|(_, record)| record.clone()))
    }

    fn cancel(&self, _job: &str) -> bool {
        false
    }

    fn moved(&self, path: &str, record: &serde_json::Value) {
        self.moves
            .borrow_mut()
            .push((path.to_owned(), record.clone()));
    }
}

struct Counter {
    r: Replica,
    device: Device,
}

impl Counter {
    fn new() -> Self {
        let (r, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, IDS)]);
        let device = Device::default();
        r.host.runtime().set_engine(device.clone());
        r.commit();
        Self { r, device }
    }

    fn root(&self) -> Value {
        Value::resource(&self.r.root(APP))
    }

    fn limit(&self) -> Value {
        self.r.read(&self.r.root(APP), "limit")
    }

    fn job(&self) -> String {
        match self.r.read(&self.r.root(APP), "job") {
            Value::Text(job) => job,
            other => panic!("the search's job reads {other:?}"),
        }
    }

    /// Invoke `action` on the search as `who`.
    fn invoke(&self, who: &tilolang_runtime::ids::Actor, action: &str) -> InvokeOutcome {
        let meta = self.r.host.package(APP).expect("the app is loaded").meta;
        let id = action_id(&meta, action);
        self.r
            .host
            .runtime()
            .invoke_action(who, (id.as_str(), vec![self.root()]))
            .unwrap_or_else(|why| panic!("{action} runs: {why}"))
    }

    /// Run the batches waiting until none does: how many ran.
    fn pump(&self) -> usize {
        let mut batches = 0_usize;
        while self.r.host.runtime().pump_step_job() {
            batches = batches.saturating_add(1);
            assert!(batches < 100_000, "the count ends");
        }
        batches
    }

    /// Set the limit as the window's number field does: through its binding.
    fn set_limit(&self, view: &ViewInstance, limit: f64) -> bool {
        let meta = self.r.host.package(APP).expect("the app is loaded").meta;
        let key = bound_key(view, &field_id(&meta, "Search", "limit"));
        matches!(
            view.edit(&key, &Value::Float(limit)),
            Ok(tilolang_runtime::EditOutcome::Applied)
        )
    }

    /// Count the primes below `limit` as an agent's call does: start the job, run its batches,
    /// and go on with the run that waits on it. What the run answered.
    fn count_as_agent(&self, view: &ViewInstance, limit: i64) -> RunOutcome {
        assert!(
            self.set_limit(view, field(limit)),
            "the limit {limit} is taken"
        );
        let InvokeOutcome::WaitsJob { run, .. } = self.invoke(&agent(), "count") else {
            panic!("an agent's count waits on its job");
        };
        self.pump();
        self.r
            .host
            .runtime()
            .job_ended(&run)
            .expect("the run goes on once its job ended")
    }
}

fn agent() -> tilolang_runtime::ids::Actor {
    tilolang_tilo::runtime::ids::MemberId::agent("scout", "phone").into()
}

fn window(c: &Counter) -> ViewInstance {
    let mut view = c.r.view(APP);
    view.poll_patches().unwrap();
    view
}

/// Follow the window as the host does: hand it every move of the jobs it reads, then redraw.
fn redraw(c: &Counter, view: &mut ViewInstance) {
    let _ = c.r.host.runtime().take_wanted_jobs();
    view.poll_patches().unwrap();
}

/// Press Count: the count starts, and the press is answered at once with its job.
fn press_count(c: &Counter, view: &ViewInstance) -> String {
    let count = button(view, "Count").expect("the window has Count");
    match view.press(&count).unwrap() {
        InvokeOutcome::Done(Value::Text(job)) => {
            assert_eq!(c.job(), job, "the search names the count it started");
            job
        }
        other => panic!("the press starts the count and is done: {other:?}"),
    }
}

fn button(view: &ViewInstance, label: &str) -> Option<String> {
    nodes(view.tree())
        .into_iter()
        .find(|n: &&UiNode| {
            n.kind == "ui.Button" && n.props.get("label") == Some(&Value::text(label))
        })
        .map(|n| n.key.clone())
}

/// The work is ordinary code: counted below each limit, it finds exactly the primes there are,
/// and a count told to stop stops part way.
#[test]
fn the_work_is_plain_testable_code() {
    let c = Counter::new();
    let view = window(&c);
    let mut primes = Vec::new();
    let mut below = 0_i64;
    for n in 2..31 {
        let RunOutcome::Done(Value::Int(found)) = c.count_as_agent(&view, n + 1) else {
            panic!("the count below {} answers", n + 1);
        };
        if found > below {
            primes.push(n);
        }
        below = found;
    }
    assert_eq!(primes, [2, 3, 5, 7, 11, 13, 17, 19, 23, 29]);
    assert_eq!(
        c.count_as_agent(&view, 100),
        RunOutcome::Done(Value::Int(25))
    );

    // A count of a hundred thousand told to stop after its first batch stops there.
    assert!(c.set_limit(&view, 100_000.0));
    let InvokeOutcome::WaitsJob { run, job } = c.invoke(&agent(), "count") else {
        panic!("the count waits on its job");
    };
    assert!(c.r.host.runtime().pump_step_job(), "one batch runs");
    c.invoke(&agent(), "cancel");
    assert_eq!(c.pump(), 1, "the batch the cancel ends, and no other");
    let moves = c.device.moves.borrow();
    let (_, last) = moves.iter().rev().find(|(path, _)| *path == job).unwrap();
    assert_eq!(last["state"], "cancelled", "the count stopped when told");
    assert!(
        last["detail"]["done"].as_i64().unwrap() < 100_000 - 2,
        "it stopped part way: {last}"
    );
    drop(moves);
    assert!(
        !matches!(
            c.r.host.runtime().job_ended(&run),
            Ok(RunOutcome::Done(Value::Int(_)))
        ),
        "a stopped count answers no count"
    );
}

/// Every write of the limit is kept to 2 to 50,000,000, and what is kept is durable.
#[test]
fn the_limit_is_validated_and_durable() {
    let c = Counter::new();
    let view = window(&c);
    assert_eq!(
        c.limit(),
        Value::Int(1_000_000),
        "a new search counts below a million"
    );
    assert!(!c.set_limit(&view, 1.0), "a limit below 2 is refused");
    assert!(
        !c.set_limit(&view, field(MAX_LIMIT.saturating_add(1))),
        "a limit above 50,000,000 is refused"
    );
    assert_eq!(
        c.limit(),
        Value::Int(1_000_000),
        "a refused limit changes nothing"
    );
    let meta = c.r.host.package(APP).unwrap().meta;
    let set = action_id(&meta, "set_limit");
    let refused = c.r.host.runtime().invoke_action(
        &agent(),
        (set.as_str(), vec![c.root(), Value::Int(MAX_LIMIT + 1)]),
    );
    assert!(
        !matches!(refused, Ok(InvokeOutcome::Done(_))),
        "an agent's limit is kept in range too: {refused:?}"
    );

    assert!(c.set_limit(&view, 100.0));
    assert_eq!(c.limit(), Value::Int(100));
    // The app opens again on the same store, as after a restart.
    let host = Host::open(c.r.doc.store(), person("ada"), None, || None).unwrap();
    host.load_builtin(SOURCE, IDS).unwrap();
    let root = host.root_of(APP).unwrap();
    assert_eq!(
        host.runtime().read(&root, "limit").unwrap(),
        Value::Int(100),
        "the limit is durable"
    );
    assert!(c.r.undo_last(), "setting the limit is undoable");
    assert_eq!(c.limit(), Value::Int(1_000_000));
}

/// Count is an action anyone can start: a press runs it in the background on the resource's
/// input, the window shows it under way, and its result replaces the spinner.
#[test]
fn counting_runs_in_the_background_on_the_resource_input() {
    let c = Counter::new();
    let meta = c.r.host.package(APP).unwrap().meta;
    let search = crate::fixtures::type_id(&meta, "Search");
    for name in ["start_count", "count", "cancel"] {
        let action = meta
            .actions
            .iter()
            .find(|action| action.name == name)
            .unwrap_or_else(|| panic!("the app publishes {name}"));
        let target = action.params.first().map(|p| p.ty.as_str());
        assert!(
            target == Some(search.as_str()) || target == Some("Search"),
            "{name} acts on the search, where the palette, agents and scripts find it: {target:?}"
        );
    }
    let mut view = window(&c);
    assert!(texts(&view).contains(&"Press Count to start.".to_owned()));
    assert!(c.set_limit(&view, 100.0));
    let job = press_count(&c, &view);
    redraw(&c, &mut view);
    assert!(
        !texts(&view).contains(&job),
        "the job's path is the app's to follow, not a title to show: {:?}",
        texts(&view)
    );
    assert!(
        texts(&view).contains(&"Counting…".to_owned()),
        "the window shows the count under way: {:?}",
        texts(&view)
    );
    assert!(view.tree().first_of_kind("ui.Spinner").is_some());
    assert!(
        button(&view, "Cancel").is_some(),
        "a running count offers Cancel"
    );

    assert!(c.pump() >= 1);
    redraw(&c, &mut view);
    assert!(
        texts(&view).contains(&"Found 25 primes below 100.".to_owned()),
        "the result replaces the spinner: {:?}",
        texts(&view)
    );
    assert!(view.tree().first_of_kind("ui.Spinner").is_none());
    assert!(
        c.r.host.runtime().job_has_ended(&job),
        "the count's job ended"
    );
}

/// A running count stops when Cancel is pressed, and the window is idle again.
#[test]
fn a_running_count_can_be_cancelled() {
    let c = Counter::new();
    let mut view = window(&c);
    assert!(c.set_limit(&view, field(MAX_LIMIT)));
    let job = press_count(&c, &view);
    assert!(c.r.host.runtime().pump_step_job(), "a first batch runs");
    redraw(&c, &mut view);
    let cancel = button(&view, "Cancel").expect("the running state offers Cancel");
    view.press(&cancel).unwrap();
    assert_eq!(c.pump(), 1, "the count stops after the batch it ran");
    redraw(&c, &mut view);
    assert!(
        texts(&view).contains(&"Press Count to start.".to_owned()),
        "the task is idle again: {:?}",
        texts(&view)
    );
    assert!(button(&view, "Cancel").is_none());
    let moves = c.device.moves.borrow();
    assert_eq!(
        moves.iter().rev().find(|(path, _)| *path == job).unwrap().1["state"],
        "cancelled",
        "the device records the count as stopped"
    );
    drop(moves);

    // Counting again starts a new job; one started over a running count stops that count first.
    redraw(&c, &mut view);
    let first = press_count(&c, &view);
    assert!(c.r.host.runtime().pump_step_job());
    redraw(&c, &mut view);
    let second = press_count(&c, &view);
    assert_ne!(first, second);
    assert_eq!(c.job(), second, "the window follows the newer count");
    c.invoke(&agent(), "cancel");
    assert!(c.pump() <= 2, "each count ends after the batch it runs");
    let moves = c.device.moves.borrow();
    assert_eq!(
        moves
            .iter()
            .rev()
            .find(|(path, _)| *path == first)
            .unwrap()
            .1["state"],
        "cancelled",
        "the older count stopped, so its answer never stands in for the newer one"
    );
}

/// An agent's Count answers with the count once its job ends, and the window shows that run
/// too; an agent that stops its call stops the count.
#[test]
fn an_agent_runs_the_count_as_a_job() {
    let c = Counter::new();
    let mut view = window(&c);
    assert_eq!(
        c.count_as_agent(&view, 100),
        RunOutcome::Done(Value::Int(25)),
        "the agent's call answers the count"
    );
    redraw(&c, &mut view);
    assert!(
        texts(&view).contains(&"Found 25 primes below 100.".to_owned()),
        "the view shows the agent's run too: {:?}",
        texts(&view)
    );

    assert!(c.set_limit(&view, field(MAX_LIMIT)));
    let InvokeOutcome::WaitsJob { run, job } = c.invoke(&agent(), "count") else {
        panic!("an agent's count waits on its job");
    };
    assert!(c.r.host.runtime().pump_step_job());
    assert!(
        c.r.host.runtime().cancel_job(&job),
        "stopping the agent's call stops its job"
    );
    assert_eq!(c.pump(), 1);
    assert!(c.r.host.runtime().job_has_ended(&job));
    assert!(
        !matches!(
            c.r.host.runtime().job_ended(&run),
            Ok(RunOutcome::Done(Value::Int(_)))
        ),
        "a stopped call answers no count"
    );
}
