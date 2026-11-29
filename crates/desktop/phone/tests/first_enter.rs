//! A phone signed in while the device keeping its workspaces answers nothing: it holds no copy
//! yet, so its list has nothing to show, and it says where the workspaces are rather than waiting
//! on the host for them. Once that device answers, the workspaces are taken in and listed.
//!
//! The reading is the one the phone's view shows ([`tilo_runtime::in_process::Devices`]): a
//! person's identity has the device, their own workspace is named, and none is held yet — the
//! page's "No workspaces here yet" while it waits for the first one.
//!
//! The daemon reads its places from the process's environment, so a phone test is one process and
//! one binary, as `offline_copy.rs` is: this one shares its `server` and `support` fixtures.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

// The server admits the phone's records through an Automerge worker: this binary is that
// worker, as the server host's own is.
tilo_automerge_isolate::test_worker!();

mod server;
mod support;

use std::time::{Duration, Instant};

#[test]
fn a_first_login_answers_at_once_while_the_host_is_away_and_lists_it_when_it_answers() {
    let (_home, server) = server::for_phone();
    // The ticket the person's laptop printed, redeemed below: the laptop answers it, never the
    // host, so the phone signs in while the device keeping its workspaces answers nothing.
    let laptop = server::laptop(&server);
    let ticket = laptop.ticket();

    // A phone killed and launched again is a fresh process: its daemon binds an endpoint of its
    // own rather than taking up the one the part that ended left in this one.
    let mut port = tilo_test_env::ScopedEnv::new();
    port.set("TILO_DEVICE_PORT", "0");
    let paused = server.host.pause();

    let mut phone = tilo_runtime::in_process::Device::start(&support::profile())
        .expect("the phone's daemon starts without its host");
    phone
        .log_in(&ticket, "Pixel")
        .expect("the phone redeems the ticket its person's laptop printed");

    // Nothing of the person's is kept here yet, and the enter that brings it is under way: the
    // list answers what it holds — nothing — at once, and the view shows their own workspace as
    // the one it waits for, never a spinner on a host that is away.
    let asked = Instant::now();
    let devices = phone
        .devices()
        .expect("the phone answers what it has while its host is away");
    let took = asked.elapsed();
    assert!(devices.signed_in, "the phone is its person's: {devices:?}");
    assert!(
        devices.workspaces.is_empty(),
        "the phone holds no workspace yet: {devices:?}"
    );
    assert!(
        devices.own.as_ref().is_some_and(|own| !own.is_empty()),
        "the phone names the workspace it waits for: {devices:?}"
    );
    assert!(
        took < Duration::from_secs(3),
        "the list waited {took:?} on the host"
    );
    // The view reads again on its next frame: a reading of what the phone holds answers at once,
    // never asking a host that is away.
    let again = Instant::now();
    phone.devices().expect("the phone answers again");
    let once_more = again.elapsed();
    assert!(
        once_more < Duration::from_secs(1),
        "a reading of what the phone holds took {once_more:?} with its host away"
    );

    // The host answers: the enter takes the person's workspaces in, and the list shows them
    // without the phone starting again.
    drop(paused);
    let back = Instant::now();
    support::until(
        "the phone takes its workspaces in once its host answers",
        || {
            let devices = phone.devices().map_err(|error| format!("{error:#}"))?;
            if devices
                .workspaces
                .iter()
                .any(|held| held.key == server.workspace)
            {
                Ok(())
            } else {
                Err(format!("the phone lists {devices:?}"))
            }
        },
    );
    let listed = back.elapsed();
    assert!(
        listed < Duration::from_secs(30),
        "the phone took {listed:?} to list the workspace its host keeps"
    );

    phone.stop().expect("the phone's daemon stops");
    drop(laptop);
}
