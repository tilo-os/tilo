//! `engine.call`, `engine.start`, `engine.job`, `engine.wait` and `engine.cancel` end to end: an
//! app's action asks the device for work by name and reads the answer as JSON; a long job is the
//! device's record, which runs the actions its start named as it moves and ends, which an action
//! or a view reads, and which an action waits on to answer what it did. A device that answers no engine work refuses, rather than pretending.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Instant;

    use tilolang_runtime::host_work::{EngineHost, JobHandlers};
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value};

    const SOURCE: &str = r#"app so.tilo.engined "Engine"

op "page.decode"
op "page.paint"
op "page.render"
op "page.unknown"

type Page {
    words: Text
    job: Text = ""
    painted: Text = ""
    steps: Int = 0
    ended: Int merge counter
}

/// How far an import of the app's own has got: what one batch of it answers.
type Batch {
    done: Int
    total: Int
    finished: Bool
}

/// What the device answered, kept where a test reads it.
action decode(p: Page) {
    match engine.call("page.decode", "first") {
        .ok(text) => {
            p.words = text
        }
        .err(why) => {
            p.words = why
        }
    }
}

/// A job: the device runs it, and runs `painted` when it ends and `moved` as it goes.
action paint(p: Page) {
    match engine.start(
        "page.paint",
        "second",
        done: j -> painted(p, j),
        progress: j -> moved(p, j),
    ) {
        .ok(job) => {
            p.job = job
        }
        .err(why) => {
            p.words = why
        }
    }
}

/// The job ended: what it made, or why it made nothing.
action painted(p: Page, j: host.Job) {
    if j.state == .done {
        p.painted = j.detail
    } else {
        p.painted = j.error
    }
}

/// A job started, and then a call of the app's own: the run replays at the call, and reads the
/// job it started the first time rather than starting another.
action paint_and_note(p: Page) {
    match engine.start("page.paint", "second", done: j -> painted(p, j)) {
        .ok(job) => {
            noted(p, job)
        }
        .err(why) => {
            p.words = why
        }
    }
}

/// Paint, and answer what the painting came to: the run waits for the job to end.
action paint_and_wait(p: Page) -> Text {
    match engine.start("page.paint", "second") {
        .ok(job) => {
            p.job = job
            let j = engine.wait(job)
            if j.state == .done {
                p.painted = j.detail
                "painted"
            } else {
                p.painted = j.error
                "not painted"
            }
        }
        .err(why) => why
    }
}

/// Paint through the action that waits: the run waits inside it, and answers what it answered.
action paint_through(p: Page) -> Text {
    let said = paint_and_wait(p)
    "through: {said}"
}

/// Keep the job's path.
action noted(p: Page, job: Text) {
    p.job = job
}

/// The job moved on.
action moved(p: Page, j: host.Job) {
    p.steps = j.done
}

/// Where the job stands now, as an action reads it once.
action looked(p: Page) {
    if let j = engine.job(p.job) {
        p.words = "{j.op}: {j.done} of {j.total}"
    } else {
        p.words = "no such job"
    }
}

/// Stop the job.
action stop(p: Page) {
    engine.cancel(p.job)
}

/// An import of the app's own: the framework calls `deal` batch after batch, with no window.
action begin(p: Page, total: Int = 12, batch: Int = 5) {
    match engine.start(j -> deal(p, total, batch, j), "", done: j -> finished_import(p, j)) {
        .ok(job) => {
            p.job = job
        }
        .err(why) => {
            p.words = why
        }
    }
}

/// One batch of the import: the items one call takes on, of the whole.
action deal(p: Page, total: Int, batch: Int, j: host.Job) -> Text {
    let next = j.done + batch
    if next >= total {
        p.steps = total
        return json.encode(Batch(done: total, total: total, finished: true))
    }
    p.steps = next
    json.encode(Batch(done: next, total: total, finished: false))
}

/// Runs once when the import ends, however it ends.
action finished_import(p: Page, j: host.Job) {
    p.ended += 1
}

/// How far the job has got, as a window shows it while it runs.
view bar(p: Page) {
    if let j = engine.job(p.job) {
        text("{j.done} of {j.total}")
    } else {
        text("not started")
    }
}

/// The picture the device drew, shown by the address it kept it at.
action drawn(p: Page) {
    match engine.picture("page.render", "third") {
        .ok(file) => {
            p.words = file.url
        }
        .err(why) => {
            p.words = why
        }
    }
}

/// A picture the device refuses reads as its words.
action drawn_unknown(p: Page) {
    match engine.picture("page.unknown", "") {
        .ok(file) => {
            p.words = file.url
        }
        .err(why) => {
            p.words = why
        }
    }
}

/// A refusal reads as the device's words, never as a success.
action refused(p: Page) {
    match engine.call("page.unknown", "") {
        .ok(text) => {
            p.words = text
        }
        .err(why) => {
            p.words = why
        }
    }
}
"#;

    const JOB: &str = "devices/ab/jobs/paint-1";

    /// What the device was asked, and how it answers.
    #[derive(Clone, Default)]
    struct Device_(
        Rc<RefCell<Vec<(String, String, String)>>>,
        Rc<RefCell<Vec<JobHandlers>>>,
        Rc<RefCell<Vec<String>>>,
        /// Every move of a job whose work is the app's own action: the path and the record.
        Rc<RefCell<Vec<(String, serde_json::Value)>>>,
        /// The job's record as the device says it stands, when a test set one.
        Rc<RefCell<Option<serde_json::Value>>>,
    );

    /// The job's record as the device that holds it says it stands.
    fn record(state: &str, detail: &serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "id": JOB,
            "op": "page.paint",
            "state": state,
            "detail": detail,
        })
    }

    impl EngineHost for Device_ {
        fn call(&self, app: &str, op: &str, input: &str) -> Result<String, String> {
            if op == "page.unknown" {
                return Err(format!("`{op}` is not this app's: {app} asks its own ops"));
            }
            if op == "page.render" {
                self.0
                    .borrow_mut()
                    .push((app.to_owned(), op.to_owned(), input.to_owned()));
                return Ok(
                    r#"{"url":"tilo-blob://drawn","name":"page.png","media":"image/png"}"#
                        .to_owned(),
                );
            }
            self.0
                .borrow_mut()
                .push((app.to_owned(), op.to_owned(), input.to_owned()));
            Ok(format!(r#"{{"op":"{op}","input":"{input}"}}"#))
        }

        fn start(
            &self,
            app: &str,
            op: &str,
            input: &str,
            handlers: &JobHandlers,
        ) -> Result<String, String> {
            self.0
                .borrow_mut()
                .push((app.to_owned(), op.to_owned(), input.to_owned()));
            self.1.borrow_mut().push(handlers.clone());
            Ok(format!("devices/ab/jobs/paint-{}", self.1.borrow().len()))
        }

        fn job(&self, path: &str) -> Result<Option<serde_json::Value>, String> {
            Ok((path == JOB).then(|| {
                self.4.borrow().clone().unwrap_or_else(|| {
                    record("running", &serde_json::json!({"done": 2, "total": 5}))
                })
            }))
        }

        fn cancel(&self, job: &str) -> bool {
            self.2.borrow_mut().push(job.to_owned());
            job == JOB
        }

        fn moved(&self, path: &str, record: &serde_json::Value) {
            self.3.borrow_mut().push((path.to_owned(), record.clone()));
        }
    }

    struct Bench {
        rt: Runtime,
        app: App,
        page: ResourceRef,
        device: Device_,
    }

    impl Bench {
        fn new(answering: bool) -> Self {
            let authority = TestAuthority::new();
            let rt = Runtime::new(ResourceStore::in_memory(), authority.clone()).unwrap();
            let device = Device_::default();
            if answering {
                rt.set_engine(device.clone());
            }
            let app = App::compile(SOURCE, &[]);
            authority.trust(&app.load(&rt));
            let page = rt.create_root("Page").unwrap();
            Self {
                rt,
                app,
                page,
                device,
            }
        }

        fn call(&self, action: &str) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), vec![Value::resource(&self.page)]))
                .unwrap()
        }

        fn words(&self) -> String {
            self.text("words")
        }

        fn text(&self, field: &str) -> String {
            match self.rt.read(&self.page, field).unwrap() {
                Value::Text(text) => text,
                other => panic!("the page's {field} reads {other:?}"),
            }
        }

        /// Start an import of the app's own: `total` items, `batch` to a call.
        fn begin(&self, total: i64, batch: i64) {
            let id = self.app.action("begin");
            let args = vec![
                Value::resource(&self.page),
                Value::Int(total),
                Value::Int(batch),
            ];
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap();
        }

        /// Run the batches of a job of the app's own action until none waits: how many ran.
        fn pump(&self) -> usize {
            let mut batches = 0_usize;
            while self.rt.pump_step_job() {
                batches = batches.saturating_add(1);
                assert!(batches < 1_000);
            }
            batches
        }

        /// The device runs what the job's start named, now that it moved to `record`: the
        /// handler it kept, filled with the job, invoked as the person who started it.
        fn moves(
            &self,
            handler: impl Fn(&JobHandlers) -> Option<serde_json::Value>,
            record: &serde_json::Value,
        ) {
            let kept = handler(&self.device.1.borrow()[0]).expect("the start named this handler");
            let call = self.rt.job_call(&kept, record).unwrap();
            self.rt.invoke_action(&me(), call).unwrap();
        }
    }

    tilo_test_env::scenario! {
        fn engine_1;

        phase a_call_asks_the_device_by_name_and_keeps_its_json;
        {
            let bench = Bench::new(true);
            bench.call("decode");
            assert_eq!(
                bench.device.0.borrow().as_slice(),
                [(
                    "so.tilo.engined".to_owned(),
                    "page.decode".to_owned(),
                    "first".to_owned()
                )],
                "the op, its input and the app asking reach the device"
            );
            assert_eq!(bench.words(), r#"{"op":"page.decode","input":"first"}"#);
        }

        phase a_job_runs_the_actions_its_start_named_as_it_moves_and_ends;
        {
            let bench = Bench::new(true);
            bench.call("paint");
            assert_eq!(
                bench.device.0.borrow().as_slice(),
                [(
                    "so.tilo.engined".to_owned(),
                    "page.paint".to_owned(),
                    "second".to_owned()
                )]
            );
            assert_eq!(bench.text("job"), JOB, "the start answers the job's path");
            let kept = bench.device.1.borrow()[0].clone();
            assert!(
                kept.done.is_some() && kept.progress.is_some(),
                "the device keeps both handlers with the job: {kept:?}"
            );

            bench.moves(
                |h| h.progress.clone(),
                &record("running", &serde_json::json!({"done": 3, "total": 5})),
            );
            assert_eq!(
                bench.rt.read(&bench.page, "steps").unwrap(),
                Value::Int(3),
                "`progress:` is handed the job as it moved"
            );
            assert_eq!(bench.text("painted"), "", "nothing ended yet");

            bench.moves(
                |h| h.done.clone(),
                &record("done", &serde_json::json!({"url": "tilo-blob://painted"})),
            );
            assert_eq!(
                bench.text("painted"),
                r#"{"url":"tilo-blob://painted"}"#,
                "`done:` is handed the job and reads what it made"
            );

            bench.moves(
                |h| h.done.clone(),
                &record(
                    "failed",
                    &serde_json::json!({"why": "the printer is out of paper"}),
                ),
            );
            assert_eq!(
                bench.text("painted"),
                "the printer is out of paper",
                "a job that failed says why in its error"
            );
        }

        phase a_replayed_run_reads_the_job_it_started_and_starts_no_other;
        {
            let bench = Bench::new(true);
            let outcome = bench.call("paint_and_note");
            assert!(
                matches!(outcome, InvokeOutcome::Done(_)),
                "the run ends: {outcome:?}"
            );
            assert_eq!(
                bench.device.0.borrow().len(),
                1,
                "the device starts the job once, not again when the run replays at its call: {:?}",
                bench.device.0.borrow()
            );
            assert_eq!(
                bench.device.1.borrow().len(),
                1,
                "one job keeps one set of handlers"
            );
            assert_eq!(
                bench.text("job"),
                JOB,
                "the call reads the path the start answered the first time"
            );
        }

        phase an_action_that_waits_on_its_job_answers_what_the_job_did;
        {
            let bench = Bench::new(true);
            let InvokeOutcome::WaitsJob { run, job } = bench.call("paint_and_wait") else {
                panic!("the run waits while the job runs");
            };
            assert_eq!(job, JOB, "it waits on the job it started");
            assert!(
                !bench.rt.job_has_ended(JOB),
                "a running job has not ended"
            );
            assert!(
                matches!(
                    bench.rt.job_ended(&run),
                    Ok(tilolang_runtime::RunOutcome::WaitsJob { .. })
                ),
                "a run asked to go on while its job still runs waits again"
            );

            *bench.device.4.borrow_mut() =
                Some(record("done", &serde_json::json!({"url": "tilo-blob://painted"})));
            assert!(bench.rt.job_has_ended(JOB));
            let ended = bench.rt.job_ended(&run).expect("the run goes on");
            assert_eq!(
                ended,
                tilolang_runtime::RunOutcome::Done(Value::text("painted")),
                "the action answers what its job did"
            );
            assert_eq!(
                bench.text("painted"),
                r#"{"url":"tilo-blob://painted"}"#,
                "the run reads the job's last record"
            );
            assert_eq!(
                bench.device.0.borrow().len(),
                1,
                "the run goes on from its journal: the job started once"
            );
        }

        phase an_action_whose_own_call_waits_answers_once_the_job_ended;
        {
            let bench = Bench::new(true);
            let InvokeOutcome::WaitsJob { run, .. } = bench.call("paint_through") else {
                panic!("the run waits while the job runs");
            };
            *bench.device.4.borrow_mut() =
                Some(record("done", &serde_json::json!({"url": "tilo-blob://painted"})));
            assert_eq!(
                bench.rt.job_ended(&run).expect("the run goes on"),
                tilolang_runtime::RunOutcome::Done(Value::text("through: painted")),
                "the outer action answers what the action it called answered"
            );
        }

        phase a_job_that_failed_or_was_stopped_reaches_the_run_that_waits;
        {
            let bench = Bench::new(true);
            let InvokeOutcome::WaitsJob { run, .. } = bench.call("paint_and_wait") else {
                panic!("the run waits while the job runs");
            };
            assert!(bench.rt.cancel_job(JOB), "the device stops the job");
            assert_eq!(bench.device.2.borrow().as_slice(), [JOB.to_owned()]);
            *bench.device.4.borrow_mut() = Some(record(
                "cancelled",
                &serde_json::json!({"why": "stopped by the person"}),
            ));
            assert_eq!(
                bench.rt.job_ended(&run).expect("the run goes on"),
                tilolang_runtime::RunOutcome::Done(Value::text("not painted")),
                "the action decides what a stopped job means"
            );
            assert_eq!(bench.text("painted"), "stopped by the person");

            // A job already over when the run reaches its wait is read at once.
            let bench = Bench::new(true);
            *bench.device.4.borrow_mut() = Some(record(
                "failed",
                &serde_json::json!({"why": "the printer is out of paper"}),
            ));
            assert_eq!(
                bench.call("paint_and_wait"),
                InvokeOutcome::Done(Value::text("not painted")),
                "nothing waits on a job that already ended"
            );
            assert_eq!(bench.text("painted"), "the printer is out of paper");
        }

        phase an_action_reads_where_a_job_stands_and_stops_it;
        {
            let bench = Bench::new(true);
            bench.call("paint");
            bench.call("looked");
            assert_eq!(bench.words(), "page.paint: 2 of 5");
            bench.call("stop");
            assert_eq!(bench.device.2.borrow().as_slice(), [JOB.to_owned()]);
        }

        phase a_window_follows_a_job_without_asking_on_a_clock;
        {
            let bench = Bench::new(true);
            bench.call("paint");
            let mut window = bench
                .rt
                .open_view(
                    &me(),
                    &bench.app.view("bar"),
                    vec![Value::resource(&bench.page)],
                )
                .unwrap();
            let shown = |window: &tilolang_runtime::ViewInstance| -> Vec<String> {
                of_kind(window.tree(), "ui.Text")
                    .into_iter()
                    .filter_map(|node| match &node.props["value"] {
                        Value::Text(text) => Some(text.clone()),
                        _ => None,
                    })
                    .collect()
            };
            assert_eq!(
                shown(&window),
                ["not started"],
                "nothing is read before the host follows it"
            );
            assert_eq!(
                bench.rt.take_wanted_jobs(),
                [JOB.to_owned()],
                "the window's read asks the host to follow the job"
            );

            bench.rt.set_job(
                JOB,
                &record("running", &serde_json::json!({"done": 4, "total": 5})),
            );
            assert!(
                window.woken(),
                "the job's move wakes the window that shows it"
            );
            window.poll_patches().unwrap();
            assert_eq!(shown(&window), ["4 of 5"]);
            assert!(
                bench.rt.take_wanted_jobs().is_empty(),
                "a job the host follows is asked for once"
            );
        }

        phase a_picture_answers_the_file_the_device_kept;
        {
            let bench = Bench::new(true);
            bench.call("drawn");
            assert_eq!(
                bench.device.0.borrow().as_slice(),
                [(
                    "so.tilo.engined".to_owned(),
                    "page.render".to_owned(),
                    "third".to_owned()
                )],
                "the op, its input and the app asking reach the device"
            );
            assert_eq!(bench.words(), "tilo-blob://drawn");
        }

        phase a_picture_the_device_refuses_reads_as_its_words;
        {
            let bench = Bench::new(true);
            bench.call("drawn_unknown");
            assert_eq!(
                bench.words(),
                "`page.unknown` is not this app's: so.tilo.engined asks its own ops"
            );
        }

        phase a_refusal_reads_as_the_device_s_words;
        {
            let bench = Bench::new(true);
            bench.call("refused");
            assert_eq!(
                bench.words(),
                "`page.unknown` is not this app's: so.tilo.engined asks its own ops"
            );
        }

        phase a_device_that_answers_no_engine_work_refuses;
        {
            let bench = Bench::new(false);
            bench.call("decode");
            assert!(
                bench.words().contains("answers no engine work"),
                "the action reads the refusal, not a success: {}",
                bench.words()
            );
        }
    }

    tilo_test_env::scenario! {
        /// A job whose work is the app's own action: called batch after batch with no window, its
        /// progress and its end are the job's record, and the job's cancel stops it.
        fn own_action_jobs;

        phase a_job_of_the_apps_own_action_runs_in_batches_in_the_background;
        {
            let bench = Bench::new(true);
            bench.begin(12, 5);
            assert!(
                bench.device.1.borrow()[0].step.is_some(),
                "the start names the app's own action as its work"
            );
            assert_eq!(bench.pump(), 3, "twelve items, five a batch");
            assert_eq!(bench.rt.read(&bench.page, "steps").unwrap(), Value::Int(12));
            let dones: Vec<i64> = bench
                .device
                .3
                .borrow()
                .iter()
                .map(|(_, record)| record["detail"]["done"].as_i64().unwrap_or(0))
                .collect();
            assert!(
                dones.windows(2).all(|pair| pair[0] <= pair[1]),
                "progress only goes on to the whole: {dones:?}"
            );
            assert_eq!(dones.last().copied(), Some(12));
        }

        phase a_second_import_shares_the_turns_with_the_first;
        {
            let bench = Bench::new(true);
            bench.begin(12, 5);
            bench.begin(18, 3);
            for expected in [5, 3, 10, 6, 12, 9] {
                assert!(bench.rt.pump_step_job());
                assert_eq!(
                    bench.rt.read(&bench.page, "steps").unwrap(),
                    Value::Int(expected)
                );
            }
            assert_eq!(bench.pump(), 3);
        }

        phase the_job_ends_once_and_its_done_runs_once;
        {
            let bench = Bench::new(true);
            bench.begin(12, 5);
            bench.pump();
            let ended = bench
                .device
                .3
                .borrow()
                .iter()
                .filter(|(_, record)| record["state"] == "done")
                .count();
            assert_eq!(ended, 1, "the job ends once: {:?}", bench.device.3.borrow());
            assert!(!bench.rt.step_jobs_waiting());
            // The device runs the action the job's done names, once.
            let record = bench.device.3.borrow().last().unwrap().1.clone();
            let done = bench.device.1.borrow()[0].done.clone().expect("done:");
            let call = bench.rt.job_call(&done, &record).unwrap();
            bench.rt.invoke_action(&me(), call).unwrap();
            assert_eq!(bench.rt.read(&bench.page, "ended").unwrap(), Value::Int(1));
        }

        phase cancelling_it_mid_way_stops_it_and_says_so;
        {
            let bench = Bench::new(true);
            bench.begin(1_000, 5);
            assert!(bench.rt.pump_step_job());
            assert!(bench.rt.pump_step_job());
            assert_eq!(bench.rt.read(&bench.page, "steps").unwrap(), Value::Int(10));
            bench.call("stop");
            assert!(bench.rt.pump_step_job(), "the batch the cancel ends");
            assert!(!bench.rt.step_jobs_waiting());
            let moves = bench.device.3.borrow();
            let states: Vec<&str> = moves
                .iter()
                .map(|(_, record)| record["state"].as_str().unwrap_or_default())
                .collect();
            assert_eq!(states.last().copied(), Some("cancelled"), "{states:?}");
            assert_eq!(
                states.iter().filter(|state| **state == "cancelled").count(),
                1,
                "a cancelled job says so once: {states:?}"
            );
            let why = moves.last().unwrap().1["detail"]["why"].clone();
            assert!(why.is_string(), "the record says why it stopped: {why}");
        }

        phase a_window_opened_mid_way_reads_its_progress;
        {
            let bench = Bench::new(true);
            bench.begin(40, 5);
            assert!(bench.rt.pump_step_job());
            assert!(bench.rt.pump_step_job());
            let shown = |bench: &Bench| -> Vec<String> {
                let window = bench
                    .rt
                    .open_view(
                        &me(),
                        &bench.app.view("bar"),
                        vec![Value::resource(&bench.page)],
                    )
                    .unwrap();
                of_kind(window.tree(), "ui.Text")
                    .into_iter()
                    .filter_map(|node| match &node.props["value"] {
                        Value::Text(text) => Some(text.clone()),
                        _ => None,
                    })
                    .collect()
            };
            assert_eq!(
                shown(&bench),
                ["10 of 40"],
                "the window shows where it stands"
            );
            let earlier = bench.device.3.borrow()[1].1.clone();
            bench.rt.set_job(JOB, &earlier);
            assert_eq!(shown(&bench), ["10 of 40"], "a late reading cannot rewind a batch");
            assert!(bench.rt.take_wanted_jobs().is_empty());
            bench.pump();
            bench.rt.set_job(JOB, &earlier);
            assert_eq!(shown(&bench), ["40 of 40"], "the window shows it done");
        }

        phase ten_thousand_items_are_a_few_calls;
        {
            let bench = Bench::new(true);
            let began = Instant::now();
            bench.begin(10_000, 500);
            let batches = bench.pump();
            let took = began.elapsed();
            assert_eq!(batches, 20, "ten thousand items, five hundred a batch");
            assert_eq!(bench.rt.read(&bench.page, "steps").unwrap(), Value::Int(10_000));
            eprintln!(
                "ten thousand items in {batches} batches took {:.3} s",
                took.as_secs_f64()
            );
        }
    }
}
