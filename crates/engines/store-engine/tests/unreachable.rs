//! A job whose device cannot be reached ends with the reason, in the words the person reads: it
//! never runs on with no answer, leaving the app's window at "Getting…" for good.

#![cfg(unix)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tilo_test_env::ScopedEnv;
use tilolang_engine::{JobSink, Provider as _, State};

#[test]
fn a_job_that_cannot_reach_the_device_ends_with_its_reason() {
    let scratch = tempfile::tempdir().expect("a scratch runtime");
    let mut env = ScopedEnv::new();
    env.set("XDG_RUNTIME_DIR", scratch.path());
    // A device endpoint with no daemon behind it: this job's change cannot be made, and saying so
    // is its end.
    env.set("TILO_DAEMON_NATIVE", scratch.path().join("native.sock"));
    let moves: Arc<Mutex<Vec<(State, Value)>>> = Arc::default();
    let sink = {
        let moves = Arc::clone(&moves);
        JobSink::new(move |state, detail| {
            moves
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((state, detail));
        })
    };
    let change = json!({"identity": "org.example.App", "kind": "uninstall"}).to_string();
    tilo_store_engine::Store
        .start("job-1", "uninstall", &change, sink)
        .expect("the job starts");

    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let ended = moves
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|(state, _)| matches!(state, State::Failed | State::Done | State::Cancelled))
            .cloned();
        if let Some((state, detail)) = ended {
            assert!(
                matches!(state, State::Failed),
                "a change no device answers ends failed: {detail}"
            );
            let why = detail
                .get("why")
                .and_then(Value::as_str)
                .unwrap_or_default();
            assert!(
                why.contains("background service isn't answering"),
                "the person reads why the change did not happen: {why:?}"
            );
            return;
        }
        assert!(Instant::now() < until, "the job never ended: {moves:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
