//! The outside services the session's own services keep records in step with
//! (`docs/architecture/apps.md` §1 and §8; `docs/designs/app-language/README.md`, "origins").
//!
//! The device's daemon runs every origin connector: the app's own launch with no window, in the
//! sandbox its signed manifest declares for that origin, one per app, origin and workspace,
//! shared by the app's instances and the session's services alike. The session asks the daemon
//! for a connection to the connectors its workspaces need ([`reconcile`]) on the shell link the
//! daemon started it with, and hands each to the service that reads that origin.
//!
//! Nothing here is per app: which origins an app has is its manifest's, and what a connector
//! does is the app runtime's.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Which connector: the app, its origin and the workspace.
pub type Key = (String, String, String);

/// The connectors the session's services reach now, by app, origin and workspace; the ones it
/// asked the daemon for and waits on; and when each refusal it heard was said, so a connector the
/// daemon answers no for is asked again after a while, never on every pass.
#[derive(Clone, Default)]
pub(crate) struct Reached {
    held: Rc<RefCell<BTreeSet<Key>>>,
    asking: Rc<RefCell<BTreeSet<Key>>>,
    refused: Rc<RefCell<BTreeMap<Key, Instant>>>,
    /// The connectors whose refusal was lifted because the workspace answered the network its app
    /// declares: each is asked once more at once, then keeps the ordinary retry its next answer
    /// gives it.
    lifted: Rc<RefCell<BTreeSet<Key>>>,
}

/// How long a connector the daemon refused is left alone before the session asks again.
const ASK_AGAIN: Duration = Duration::from_secs(10);

/// Start the connectors the session's services keep records in step with
/// (`docs/architecture/apps.md` §1, §8): for each origin a service names, the process of the app
/// whose package declares it, in the sandbox its signed manifest gives that origin, and the service
/// reached through it.
/// A connector is the app's own launch with no window, which the device's daemon runs: it alone
/// has the network and the ownership its sandbox gives it. A session whose connector cannot be
/// reached says why and goes on: the app's records then stand as they are, and its views show
/// what they last held.
///
/// A workspace needs an app's connector while it has a place of that app's records, or a window
/// of the app there: one workspace's connector writes that workspace's record and its media
/// scope, so a record the record service keeps per workspace is kept in step in each workspace
/// that shows it, never only in the one in front. `reconcile` runs every pass: it reaches the
/// connectors the shell's workspaces now need and forgets the ones none does, which the daemon
/// keeps running for the app's instances.
pub(crate) fn reconcile(session: &crate::Session) {
    // An origin's own crate registers how the platform reaches its connector, so a session reaches
    // one without naming the crate that keeps the service.
    tilolang_mail::register();
    tilolang_youtube::register();
    tilolang_music::register();
    tilolang_calendar::register();
    let connectors = session.shared.services.borrow().connectors();
    if connectors.is_empty() {
        return;
    }
    let wake = session.shared.wake_handle.clone();
    // The service that keeps an origin in step is told what wakes the loop: an answer from the
    // service it asked, which the next pass polls and writes.
    session.shared.services.borrow_mut().wake_origins(&wake);
    let Some(apps) = session.shared.launch.clone() else {
        return;
    };
    // Every workspace the shell holds, by id, and the apps whose records stand in it: what may
    // need a connector there. A workspace with no place of an app's records needs none, however
    // the person moves between workspaces.
    let mut wanted: BTreeSet<Key> = BTreeSet::new();
    for (workspace, records) in session.shared.layout.borrow().records_by_workspace() {
        for app in records.iter().filter_map(|record| app_of(session, record)) {
            for connector in &connectors {
                if connector.app == app {
                    wanted.insert((app.clone(), connector.origin.clone(), workspace.clone()));
                }
            }
        }
    }
    // An app the session runs itself keeps its records here, with no place of it on the shell: the
    // person's actions on those records — a search, an agent's task — queue what the outside
    // service answers, so that app's origin runs in the workspace in front whether or not a place
    // shows it. Without it an app whose only surface is the record it holds could not reach its
    // service at all.
    let active = session.shared.active_workspace_id();
    if !active.is_empty() {
        let runs = |app: &str| session.shared.services.borrow().module(app).is_some();
        for connector in &connectors {
            if runs(&connector.app) {
                wanted.insert((
                    connector.app.clone(),
                    connector.origin.clone(),
                    active.clone(),
                ));
            }
        }
    }
    // A workspace that runs no version of the app, or whose members took the grant installing it
    // gave back, refuses every change its origin makes: its origin runs nowhere there.
    let mut decided: std::collections::BTreeMap<(String, String), bool> =
        std::collections::BTreeMap::new();
    let needed: BTreeSet<Key> = wanted
        .into_iter()
        .filter(|(app, _, workspace)| {
            *decided
                .entry((workspace.clone(), app.clone()))
                .or_insert_with(|| keeps_its_records(session, workspace, app))
        })
        .collect();
    // The connectors no workspace needs any more are forgotten: the daemon keeps each running for
    // the app's instances, and a workspace that shows the app again reaches it once more.
    session
        .origins
        .held
        .borrow_mut()
        .retain(|key| needed.contains(key));
    session
        .origins
        .asking
        .borrow_mut()
        .retain(|key| needed.contains(key));
    session
        .origins
        .refused
        .borrow_mut()
        .retain(|key, _| needed.contains(key));
    session
        .origins
        .lifted
        .borrow_mut()
        .retain(|key| needed.contains(key));
    let processes = match apps.device_processes() {
        Ok(processes) => processes,
        Err(error) => {
            if needed
                .iter()
                .any(|key| !session.origins.held.borrow().contains(key))
            {
                tracing::warn!(%error, "no outside origin is reached: its records stand as they are");
            }
            return;
        }
    };
    for key in needed {
        // A connector the daemon refused for lack of the network its app declares is asked at
        // once once the workspace answered that network, rather than after the backoff: what
        // refused it was the question, and the answer lifts it.
        if apps.workspace_named(&key.2).answers_reach(&key.0) {
            let mut lifted = session.origins.lifted.borrow_mut();
            if !lifted.contains(&key) {
                session.origins.refused.borrow_mut().remove(&key);
                lifted.insert(key.clone());
            }
        } else {
            session.origins.lifted.borrow_mut().remove(&key);
        }
        reach(
            key,
            &processes,
            &session.origins,
            &session.shared.services,
            &session.shared.landings,
        );
    }
}

/// Ask the device's daemon for the connector `key` names, off the loop, and reach the service
/// through it once the answer lands: the loop never waits on its device. A connector already
/// reached needs nothing; one already asked for is not asked again; and one the daemon refused is
/// asked again only once [`ASK_AGAIN`] went by, so a connector that cannot run says so once in a
/// while rather than every pass.
fn reach(
    key: Key,
    processes: &runtime_portal::device_processes::Device,
    origins: &Reached,
    services: &Rc<RefCell<tilo_service::Services>>,
    landings: &crate::landing::Landings,
) {
    if origins.held.borrow().contains(&key) {
        return;
    }
    {
        let mut asking = origins.asking.borrow_mut();
        if asking.contains(&key) {
            return;
        }
        let refused = origins.refused.borrow();
        if refused
            .get(&key)
            .is_some_and(|at| Instant::now().saturating_duration_since(*at) < ASK_AGAIN)
        {
            return;
        }
        drop(refused);
        asking.insert(key.clone());
    }
    // The ask blocks on the device's answer, so it runs on a thread of its own; its answer lands
    // on the loop, where the connection reaches the service that keeps the origin's records.
    let (done, answer) = tilo_actions::remote::pending();
    let asked = key.clone();
    let processes = processes.clone();
    std::thread::spawn(move || {
        let (app, origin, workspace) = asked;
        done.complete(processes.origin(&app, &origin, &workspace));
    });
    let origins = origins.clone();
    let services = Rc::clone(services);
    landings.then(answer, move |answer| {
        origins.asking.borrow_mut().remove(&key);
        let Some(reached) = answer else {
            return;
        };
        let (app, origin, workspace) = (&key.0, &key.1, &key.2);
        let reached = reached
            .map_err(|error| format!("{app}'s {origin} is not reached: {error}"))
            .and_then(|connection| {
                tilo_service::Service::connect(&mut *services.borrow_mut(), origin, connection)
                    .map_err(|error| format!("{app}'s {origin} is not reached: {error}"))
            });
        match reached {
            Ok(()) => {
                origins.refused.borrow_mut().remove(&key);
                origins.held.borrow_mut().insert(key);
            }
            Err(error) => {
                tracing::warn!(
                    app = %app,
                    origin = %origin,
                    workspace = %workspace,
                    %error,
                    "an outside origin's connector does not run: its records stand as they are"
                );
                origins.refused.borrow_mut().insert(key, Instant::now());
            }
        }
    });
}

/// The app the record `resource` belongs to, when it is one the shell holds: `tl:<app>:<id>` names
/// its app, and an app's own resources (`<app>.<Kind>`) name theirs in the catalogue.
fn app_of(session: &crate::Session, resource: &str) -> Option<String> {
    resource
        .strip_prefix("tl:")
        .and_then(|rest| rest.split_once(':'))
        .map(|(app, _)| app.to_owned())
        .or_else(|| {
            session
                .shared
                .services
                .borrow()
                .resources()
                .into_iter()
                .find(|spec| spec.id.as_str() == resource)
                .and_then(|spec| spec.app().map(str::to_owned))
        })
}

/// Whether `workspace` lets `app` keep its own records by itself, as the policy `session`'s
/// view holds of it now answers: the decision every admission of a write the app makes alone
/// takes ([`tilo_action_policy::roles::app_keeps_its_records`]).
///
/// A workspace that runs no version of the app, or whose members took the grant installing it
/// gave back, refuses each change the app's origin makes. Reaching its connector there would
/// write nothing but refusals, on every call, so it is not reached.
fn keeps_its_records(session: &crate::Session, workspace: &str, app: &str) -> bool {
    session.shared.view.as_ref().is_some_and(|view| {
        view.policy(workspace).is_ok_and(|policy| {
            tilo_action_policy::roles::app_keeps_its_records(
                &policy,
                app,
                &tilo_action_policy::Context::at_time(tilo_clock::wall()),
            )
        })
    })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::arithmetic_side_effects,
        reason = "test fixtures: a failed step is the assertion"
    )]

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::{Key, Reached, reach};

    /// A device slow to answer is never waited on: asking for a connector returns at once, the
    /// answer lands on a later pass, and a refusal it brought is not asked for again at once. A
    /// desktop whose loop waited on its device would freeze for the person.
    #[test]
    fn a_connector_the_device_is_slow_to_answer_is_asked_for_off_the_loop() {
        let woke = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&woke);
        let landings = crate::landing::Landings::new(Arc::new(move || {
            flag.store(true, Ordering::Release);
        }));
        let services = std::rc::Rc::new(std::cell::RefCell::new(tilo_service::Services::default()));
        let origins = Reached::default();
        let slow = runtime_portal::device_processes::Device::over(Arc::new(|| {
            std::thread::sleep(super::ASK_AGAIN / 60);
            Err(std::io::Error::other("this device serves no connector"))
        }));
        let key: Key = (
            "so.tilo.mail".to_owned(),
            "imap".to_owned(),
            "w1".to_owned(),
        );

        let began = std::time::Instant::now();
        reach(key.clone(), &slow, &origins, &services, &landings);
        assert!(
            began.elapsed() < super::ASK_AGAIN / 30,
            "asking the device returns at once, not after {:?}",
            began.elapsed()
        );
        assert!(
            origins.asking.borrow().contains(&key),
            "the loop waits for the answer on a later pass"
        );

        // The answer lands with the loop's next pass.
        let deadline = std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(10))
            .expect("ten seconds fits");
        while !origins.refused.borrow().contains_key(&key) {
            landings.land();
            assert!(
                std::time::Instant::now() < deadline,
                "the device's answer lands"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            !origins.asking.borrow().contains(&key),
            "the connector is no longer asked for"
        );
        assert!(
            woke.load(Ordering::Acquire),
            "the loop is woken with the answer"
        );

        // The refusal stands for a while: the device is not asked again on every pass.
        let began = std::time::Instant::now();
        reach(key.clone(), &slow, &origins, &services, &landings);
        assert!(
            began.elapsed() < super::ASK_AGAIN / 30,
            "a refused connector is not asked for at once"
        );
        assert!(
            !origins.asking.borrow().contains(&key),
            "and nothing new waits on it"
        );
    }
}
