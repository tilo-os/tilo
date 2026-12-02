//! What a window's app reads of the actions it shows, over the connection the daemon serves it
//! ([`crate::device::shown`]): each decided with the person's ordinary answer in the workspace
//! keeping its record.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tilo_actions::remote::{ActionProvider as _, Caller};
use tilo_actions::shown::{ActionVerdict, NOT_HERE, Refusal, ShownAction, ShownAsk};
use tilo_actions::{ActionKind, ActionNeed};

use crate::RuntimeServices as _;
use crate::device::services::Daemon;
use crate::device::services::tests::isolated_root;

const TEST: &str =
    "device::shown_tests::a_window_reads_what_its_device_says_of_each_action_it_shows";

/// A window's app reads, over its own connection, what the device says of the actions it shows:
/// one of a record this device's person owns is allowed, one kept in a workspace this device does
/// not keep is refused in words the person reads.
#[test]
fn a_window_reads_what_its_device_says_of_each_action_it_shows() {
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let at = crate::seats::AppAt {
        app: "so.tilo.notes".to_owned(),
        workspace: workspace.clone(),
        pid: std::process::id(),
        acts_for: crate::seats::ActsFor::App,
    };
    let line = super::live_speaking::tests::app_connection(&daemon, &at);
    let caller = Caller::launched("so.tilo.notes").in_workspace(&workspace);
    let need = ActionNeed::of(ActionKind::Undoable);
    let here = ShownAction::new(
        Some(&workspace),
        "so.tilo.notes",
        ("test.playback", "person:test.playback", "mute"),
        &need,
    );
    let away = ShownAction::new(
        Some(&uuid::Uuid::new_v4().to_string()),
        "so.tilo.notes",
        ("test.playback", "person:test.playback", "mute"),
        &need,
    );
    let ask = ShownAsk {
        actions: vec![here.clone(), away.clone()],
        after: None,
        wait_ms: None,
    };
    let deadline = Instant::now() + tilo_test_env::hang_bound();
    let decisions = loop {
        let answer = line
            .shown_actions(&caller, ask.clone())
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten();
        match answer {
            Some(Ok(decisions)) => break decisions,
            other => {
                assert!(
                    Instant::now() < deadline,
                    "this device never decided what its window shows: {other:?}"
                );
                std::thread::park_timeout(Duration::from_millis(50));
            }
        }
    };
    // Besides each action shown, the device answers it as declared, which a record the window
    // was not asked about takes.
    let said = |action: &ShownAction| {
        decisions
            .iter()
            .find(|decision| &decision.action == action)
            .map(|decision| decision.verdict.clone())
    };
    assert_eq!(
        said(&here),
        Some(ActionVerdict::Allowed),
        "the owner of the workspace that keeps the record may run its action"
    );
    assert_eq!(
        said(&away),
        Some(ActionVerdict::Refused(Refusal::unnamed(NOT_HERE))),
        "a workspace this device does not keep is refused in words the person reads"
    );
}

/// The tree an app's connection is answered by answers its window's ask itself, with no
/// action-line in between: the connection's provider chain decides shown actions, so a refusal
/// seen at a window's ask is the connection's, never the chain's.
#[test]
fn the_apps_tree_answers_what_its_window_shows() {
    const TEST: &str = "device::shown_tests::the_apps_tree_answers_what_its_window_shows";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let at = crate::seats::AppAt {
        app: "so.tilo.notes".to_owned(),
        workspace: workspace.clone(),
        pid: std::process::id(),
        acts_for: crate::seats::ActsFor::App,
    };
    let (tree, caller) = daemon.app_tree(&at).expect("the app's tree");
    let need = ActionNeed::of(ActionKind::Undoable);
    let here = ShownAction::new(
        Some(&workspace),
        "so.tilo.notes",
        ("test.playback", "person:test.playback", "mute"),
        &need,
    );
    let ask = ShownAsk {
        actions: vec![here.clone()],
        after: None,
        wait_ms: None,
    };
    let answer = tree
        .shown_actions(&caller, ask)
        .wait_timeout(Duration::from_secs(20))
        .ok()
        .flatten();
    let decisions = answer
        .expect("the app's tree answers its window's ask")
        .expect("the app's tree decides the actions");
    let said = decisions
        .iter()
        .find(|decision| decision.action == here)
        .map(|decision| decision.verdict.clone());
    assert_eq!(
        said,
        Some(ActionVerdict::Allowed),
        "the app's tree decides the record's own action: {decisions:?}"
    );
}

/// The program of an app's held connection, which the daemon launched with no window open, is
/// decided as the person who holds the connection, as its launch recorded: an action of a record
/// its holder owns is theirs to run, one held by a person who is no member of the workspace is
/// refused, and a connection nobody holds is told so on every call, never answered as this
/// device's person.
#[test]
#[expect(clippy::too_many_lines, reason = "one connection, held three ways")]
fn a_connections_program_is_decided_as_the_person_who_holds_it() {
    const TEST: &str =
        "device::shown_tests::a_connections_program_is_decided_as_the_person_who_holds_it";
    const APP: &str = "so.tilo.notes";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let holder = daemon.person_id();
    let stranger = hex::encode([7_u8; 32]);
    let held_by = |acts_for| crate::seats::AppAt {
        app: APP.to_owned(),
        workspace: workspace.clone(),
        pid: std::process::id(),
        acts_for,
    };
    let need = ActionNeed::of(ActionKind::Undoable);
    let here = ShownAction::new(
        Some(&workspace),
        APP,
        ("test.playback", "person:test.playback", "mute"),
        &need,
    );
    let ask = ShownAsk {
        actions: vec![here.clone()],
        after: None,
        wait_ms: None,
    };
    // What the program's own connection is told of the record's action: once the device answers
    // it, waited for while it is still opening the workspace when `settles`.
    let verdict = |at: &crate::seats::AppAt, settles: bool| {
        let caller = Caller::launched(APP).in_workspace(&workspace);
        let deadline = Instant::now() + tilo_test_env::hang_bound();
        loop {
            let line = super::live_speaking::tests::app_connection(&daemon, at);
            let answer = line
                .shown_actions(&caller, ask.clone())
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten();
            match answer {
                Some(Ok(decisions)) => {
                    break Ok(decisions
                        .into_iter()
                        .find(|decision| decision.action == here)
                        .map(|decision| decision.verdict));
                }
                Some(Err(error)) if !settles || Instant::now() >= deadline => {
                    break Err(error.to_string());
                }
                other => {
                    assert!(
                        Instant::now() < deadline,
                        "the connection was never answered: {other:?}"
                    );
                    std::thread::park_timeout(Duration::from_millis(50));
                }
            }
        }
    };

    let held = held_by(crate::seats::ActsFor::Holder(
        holder.clone(),
        daemon.apps().signed_for_test((&workspace, APP), &holder),
    ));
    let caller = daemon
        .app_caller(&held)
        .expect("a held connection has a caller");
    assert_eq!(
        caller.launched_app().map(ToString::to_string).as_deref(),
        Some(APP),
        "it is still the app the daemon launched"
    );
    assert_eq!(
        caller.acting().person_id(),
        Some(holder.as_str()),
        "on behalf of the person who holds its connection"
    );
    assert!(
        verdict(&held_by(crate::seats::ActsFor::App), true).is_ok(),
        "the device answers once it has opened the workspace"
    );
    // Its holder owns the workspace, but recorded no delegation of the connection: the device's
    // signed word about the program holds only while one is live.
    let refused =
        verdict(&held, false).expect_err("a program with no live delegation is answered nothing");
    assert!(
        refused.contains(crate::seats::NOBODY_HOLDS),
        "it is told why in those words: {refused}"
    );

    let held_by_stranger = held_by(crate::seats::ActsFor::Holder(
        stranger.clone(),
        daemon.apps().signed_for_test((&workspace, APP), &stranger),
    ));
    assert_eq!(
        daemon
            .app_caller(&held_by_stranger)
            .expect("a held connection has a caller")
            .acting()
            .person_id(),
        Some(stranger.as_str()),
        "another holder's connection acts for them, never this device's person"
    );
    assert_ne!(
        verdict(&held_by_stranger, false),
        Ok(Some(ActionVerdict::Allowed)),
        "a holder who is no member of the workspace runs nothing of its record"
    );

    let unheld = held_by(crate::seats::ActsFor::Nobody);
    assert_eq!(
        daemon
            .app_caller(&unheld)
            .map_err(|error| error.to_string())
            .err()
            .as_deref(),
        Some(crate::seats::NOBODY_HOLDS),
    );
    let refused =
        verdict(&unheld, false).expect_err("a connection nobody holds is answered nothing");
    assert!(
        refused.contains(crate::seats::NOBODY_HOLDS),
        "it is told why in those words: {refused}"
    );
}

/// An agent at an app's window is answered what the workspace grants the agent, never what its
/// person may: through the app's own tree, the person's window is allowed the record's action and
/// the person's agent, which the workspace never made a member, is refused that same action.
#[test]
fn an_agent_at_a_window_is_told_its_own_answers_and_never_its_persons() {
    const TEST: &str =
        "device::shown_tests::an_agent_at_a_window_is_told_its_own_answers_and_never_its_persons";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let at = crate::seats::AppAt {
        app: "so.tilo.notes".to_owned(),
        workspace: workspace.clone(),
        pid: std::process::id(),
        acts_for: crate::seats::ActsFor::App,
    };
    let (tree, person) = daemon.app_tree(&at).expect("the app's tree");
    let here = ShownAction::new(
        Some(&workspace),
        "so.tilo.notes",
        ("test.playback", "person:test.playback", "mute"),
        &ActionNeed::of(ActionKind::Undoable),
    );
    let said = |caller: &Caller| {
        let ask = ShownAsk {
            actions: vec![here.clone()],
            after: None,
            wait_ms: None,
        };
        tree.shown_actions(caller, ask)
            .wait_timeout(Duration::from_secs(20))
            .ok()
            .flatten()
            .expect("the app's tree answers")
            .expect("the app's tree decides the actions")
            .into_iter()
            .find(|decision| decision.action == here)
            .map(|decision| decision.verdict)
    };
    assert_eq!(
        said(&person),
        Some(ActionVerdict::Allowed),
        "the workspace's owner may run its record's action"
    );
    let agent = Caller::local_agent("helper", daemon.person_id()).in_workspace(&workspace);
    assert!(
        matches!(said(&agent), Some(ActionVerdict::Refused(_))),
        "their agent, which the workspace grants nothing, is refused it"
    );
}

/// A notice that leaves the decisions as they stand is not the answer a held ask promised: the
/// ask holds until what it decides differs or its time is up. A device that answered such a
/// notice early would tell every window it does not hold waits, and set each polling.
#[test]
fn a_notice_that_leaves_the_decisions_standing_does_not_answer_a_held_ask() {
    const TEST: &str = "device::shown_tests::a_notice_that_leaves_the_decisions_standing_does_not_answer_a_held_ask";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let at = crate::seats::AppAt {
        app: "so.tilo.notes".to_owned(),
        workspace: workspace.clone(),
        pid: std::process::id(),
        acts_for: crate::seats::ActsFor::App,
    };
    let line = super::live_speaking::tests::app_connection(&daemon, &at);
    let caller = Caller::launched("so.tilo.notes").in_workspace(&workspace);
    let shown = ShownAction::new(
        Some(&workspace),
        "so.tilo.notes",
        ("test.playback", "person:test.playback", "mute"),
        &ActionNeed::of(ActionKind::Undoable),
    );
    // What the window shows now: the decisions the held ask names.
    let first = line
        .shown_actions(
            &caller,
            ShownAsk {
                actions: vec![shown.clone()],
                after: None,
                wait_ms: None,
            },
        )
        .wait_timeout(Duration::from_secs(20))
        .ok()
        .flatten()
        .expect("the device answers")
        .expect("the device decides the actions");
    let revision = tilo_actions::shown::decisions_revision(&first);
    let wait_ms = 500;
    let ask = ShownAsk {
        actions: vec![shown],
        after: Some(revision.clone()),
        wait_ms: Some(wait_ms),
    };
    let waiting = std::thread::spawn(move || {
        let began = Instant::now();
        let answer = line
            .shown_actions(&caller, ask)
            .wait_timeout(Duration::from_secs(20))
            .ok()
            .flatten();
        (began.elapsed(), answer)
    });
    // Something every decision here reads announces a write, and the decisions stay as they are.
    std::thread::sleep(Duration::from_millis(80));
    tilo_identity::policy_change::announce();
    std::thread::sleep(Duration::from_millis(120));
    tilo_identity::policy_change::announce();
    let (waited, answer) = waiting.join().expect("the ask's thread");
    assert!(
        waited >= Duration::from_millis(400),
        "a notice that moved nothing answered the held ask after {waited:?}, before its \
         {wait_ms} ms wait was up"
    );
    let answer = answer
        .expect("the device answers the held ask once its wait is up")
        .expect("the device decides the actions");
    assert_eq!(
        tilo_actions::shown::decisions_revision(&answer),
        revision,
        "the held ask answered with the decisions it showed"
    );
}
