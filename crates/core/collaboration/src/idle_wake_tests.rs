// An idle collaboration connection costs no wake. Nothing here sends,
// nothing arrives, and no timer asks whether something did: the shovel
// thread sleeps until the broker, the app or the identity service hands it
// something. A thread that wakes with nothing to do spends a still
// desktop's battery, so each case holds a connection with nothing to do and
// counts the wakeups of the thread that serves it.

use tilo_test_env::idle::{asleep_runs, blocked};

/// How long a connection is held with nothing to do. The shortest poll this
/// code has ever used asks ten times a second, which shows as twenty
/// wakeups in here.
const IDLE_HELD: Duration = Duration::from_secs(2);

/// The shovel thread serving `manager`, once it runs.
#[cfg(unix)]
fn shovel_thread(manager: &CollaborationManager) -> String {
    let mut tid = None;
    eventually("the shovel runs", || {
        tid = manager.shovel_thread();
        tid.is_some()
    });
    tid.expect("the shovel runs").to_string()
}

/// How many times thread `tid` woke over [`IDLE_HELD`] with nothing to do.
///
/// Counted as the wakeups of a thread asleep at both ends: a thread blocked
/// on its source is scheduled in only when that source has something for it.
#[cfg(unix)]
fn wakes_while_held(tid: &str) -> u64 {
    let settled = asleep_runs(tid);
    thread::sleep(IDLE_HELD);
    asleep_runs(tid).saturating_sub(settled)
}

/// A connection that joined its route with nothing to send or receive holds
/// still: the shovel wakes for nothing at all.
#[test]
#[cfg(unix)]
fn an_idle_connection_wakes_nothing() {
    let (fd, captures, _thread) = stand_up_fake_broker(FakeBroker::default());
    let manager =
        CollaborationManager::from_sdk_fd_for_test(fd, "lifecycle-test", Uuid::new_v4());
    let tid = shovel_thread(&manager);
    // The route is ready before its streams and its live activity are: those are asked after it,
    // and their answers wake the shovel once more. The connection is idle once its last stream
    // is asked, the host has answered every call, and the shovel took the answers in and sleeps.
    eventually("the connection's last stream to be asked", || {
        captures
            .lock()
            .unwrap()
            .subscribed
            .iter()
            .any(|(_, topic)| matches!(topic, Topic::Invocations { .. }))
    });
    // Still: between two looks nothing was asked, nothing is unanswered, and the shovel did not
    // run and sleeps.
    let mut seen = None;
    eventually("the shovel to take in every answer and sleep", || {
        let (calls, answered) = {
            let captures = captures.lock().unwrap();
            (captures.calls, captures.unanswered == 0)
        };
        let now = (calls, asleep_runs(&tid));
        let still = answered && blocked(&tid) && seen == Some(now);
        seen = Some(now);
        still
    });
    assert_eq!(
        wakes_while_held(&tid),
        0,
        "the shovel woke with nothing to send or receive"
    );
    // The connection is still the one held: the count is of a live thread.
    assert!(manager.is_connected(), "the connection ended meanwhile");
}
