//! Asks to replay what the store keeps for a workspace come in bursts: every app surface that
//! arrives asks once per workspace, and so does every change of the apps a replay takes in. Each
//! replay judges every write the store keeps, so a burst run side by side holds the device's reads
//! and writes for as long as the slowest of them. A burst runs one replay, and one more after it
//! for what landed meanwhile, never one per ask.

use std::sync::atomic::Ordering;

use tilo_lock::MutexRecover as _;

use super::super::fixtures::{hosting_device, test_host};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_burst_of_asks_to_replay_runs_one_replay_and_one_after_it() {
    // Every app surface that arrives in the process asks each workspace it follows to replay, so
    // another test declaring its app would add replays to this count: none runs beside it.
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "a_burst_of_asks_to_replay_runs_one_replay_and_one_after_it",
    ) {
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let host = test_host(scratch.path(), &key, &cert).await;
    let workspaces = host.workspaces().clone();
    let workspace = workspaces.create("Lounge").await.unwrap().workspace;
    // The founding writes the apps it starts with after the make answers, and that change of
    // its apps asks for a replay of its own.
    super::super::fixtures::founding_apps_written(&workspaces, &workspace).await;
    let idle = || {
        !workspaces
            .inner
            .replaying
            .lock_recover()
            .contains_key(&workspace)
    };
    tilo_test_env::wait_until("the founding's own replays to end", idle);
    let before = workspaces.inner.replays.load(Ordering::Relaxed);

    // Fifty surfaces arrive at once: the first ask starts a replay, the rest ask for one after it.
    for _ in 0..50 {
        workspaces.replay_soon(workspace.clone());
    }
    tilo_test_env::wait_until("the burst's replays to end", idle);
    assert_eq!(
        workspaces.inner.replays.load(Ordering::Relaxed) - before,
        2,
        "fifty asks replay once, and once more for what landed while the first ran"
    );

    // An ask once they ended starts a replay of its own: none is lost to the one before.
    workspaces.replay_soon(workspace.clone());
    tilo_test_env::wait_until("the next ask's replay to end", idle);
    assert_eq!(workspaces.inner.replays.load(Ordering::Relaxed) - before, 3);
}
