//! How long an app already on the device takes to answer its first call when it starts with no
//! window. Timing depends on the machine having room, so these tests are the `budgets` filter's
//! (.config/nextest-filters.toml): the `app-open-budget` check in t.toml runs them where t has
//! room, and the daemon's ordinary test run leaves them out.

use serde_json::json;

use crate::language::agent_fixture::act;
use crate::language::host;

/// How long an agent's first command of a workspace's Terminal may take: the app started with no
/// window, its package loaded, the workspace's shell opened and the command run and recorded.
/// Measured at about two seconds where the machine had room, so this is twice that and just
/// under the agent's own wait of five: a run past it answers late, and has left something on the
/// path the command does not need.
const BUDGET: std::time::Duration = std::time::Duration::from_secs(4);

/// A workspace's Terminal answers an agent's first command within the budget an app a device
/// already has is held to: started with no window, its package loaded, the workspace's shell
/// opened and the command run and recorded, all in the answer to one call.
#[test]
fn the_first_run_of_an_app_with_no_window_answers_within_its_budget() {
    host::run_with(&["terminal"], |host| async move {
        let agent = host.agent();
        let began = std::time::Instant::now();
        let (ran, failed) = act(&agent, "terminal#run", json!({"command": "echo first"})).await;
        let took = began.elapsed();
        assert!(
            !failed && ran.contains("first"),
            "the first command runs: {ran}"
        );
        assert!(
            took <= BUDGET,
            "the first run of Terminal with no window opens it, opens the workspace's shell and \
             runs the command within {BUDGET:?}, and it took {took:?}: {ran}"
        );
    });
}
