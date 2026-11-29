//! A phone that keeps its workspace starts and lists it while the device keeping it does not
//! answer, joins its own window to it on the copy, and takes the person's list up again seconds
//! after that device answers. Signed into a further workspace whose copy has not arrived, it goes
//! on listing the copies it keeps while that login's enter runs, and names the new one once it is
//! in.
//!
//! The phone's own window reads the copy the phone keeps: the person's part starts on it, and
//! what changes there is synced once the host is back. Nothing on that path waits for the host,
//! which is why a relaunched phone is usable on a train.
//!
//! The daemon reads its places from the process's environment, so each phone test is one process
//! and one binary, as `workspace_apps.rs` is: this one shares its `server` and `support` fixtures.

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

use server::Joined;
use tilo_server_protocol::workspaces::IDENTITY_LIST;
use tilo_workspace_service::workspaces::{person_list, person_workspace};

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one phone's whole story: it lists, opens, reads, and is signed into a further \
              workspace, each checked where it happens"
)]
fn a_phone_kept_copy_lists_and_opens_before_its_host_and_joins_it_again_soon() {
    let (_home, server) = server::for_phone();
    let Joined { laptop, phone, .. } = server::joined(&server);

    // A workspace the person made while the phone was off is on their list, as the device that
    // keeps their root writes it there. It is written before the host is paused, which is what
    // stops its runtime answering.
    let later = server.host.create("Later");
    let listed = person_list::listing(&later, "Later", None);
    let own = server.own();
    let workspaces = server.workspaces();
    let listing =
        person_workspace::apply_actions_on(&workspaces, &own, IDENTITY_LIST, listed, None);
    server.runtime.block_on(listing).unwrap();

    phone.stop().expect("the phone's daemon stops");
    let paused = server.host.pause();

    // A phone killed and launched again is a fresh process: its daemon binds an endpoint of its
    // own rather than taking up the one the part that ended left in this one.
    let mut port = tilo_test_env::ScopedEnv::new();
    port.set("TILO_DEVICE_PORT", "0");

    // Started while the device keeping its workspace answers nothing, the phone lists what it
    // keeps and joins its window to that workspace at once.
    let started = std::time::Instant::now();
    let phone = tilo_runtime::in_process::Device::start(&support::profile())
        .expect("the phone's daemon starts without its host");
    let devices = phone.devices().expect("the phone lists what it keeps");
    let list = started.elapsed();
    assert!(
        devices.signed_in
            && devices
                .workspaces
                .iter()
                .any(|held| held.key == server.workspace),
        "the phone lists the workspace it keeps: {devices:?}"
    );
    assert!(list.as_secs() < 2, "the list waited {list:?} on the host");
    let entered = std::time::Instant::now();
    let connection = phone
        .window_connection("so.tilo.phone", &server.workspace)
        .expect("the phone's window joins the workspace it keeps");
    let open = entered.elapsed();
    drop(connection);
    assert!(open.as_secs() < 2, "the window joined after {open:?}");

    // What the person was told is read from the copy the phone keeps, not asked of a host that
    // is away.
    let actions = phone.person_actions().expect("the phone's daemon runs");
    let told_at = std::time::Instant::now();
    let told = actions
        .told(&server.workspace, 0, 0, "Phone")
        .expect("the phone reads what the person was told from its copy");
    let told_took = told_at.elapsed();
    assert!(
        told_took < std::time::Duration::from_secs(1),
        "what the person was told took {told_took:?} with the host away: {told:?}"
    );
    // A call the host alone answers is refused at once, saying the device keeping the workspace
    // is away, never held for a call's deadline.
    let call_at = std::time::Instant::now();
    let refused = actions
        .person_action(
            &server.workspace,
            tilo_actions::remote::ACCOUNTS_PROVIDER,
            "accounts",
            "list",
            serde_json::Map::new(),
        )
        .expect_err("the host keeping the workspace is away");
    let call_took = call_at.elapsed();
    assert!(
        call_took < std::time::Duration::from_secs(5),
        "a call the away host alone answers took {call_took:?}: {refused:#}"
    );
    assert!(
        format!("{refused:#}").contains("away"),
        "the refusal says the device keeping the workspace is away: {refused:#}"
    );

    // The host answers again: the person's list names the workspace made while the phone was off
    // within a few seconds, without the phone starting again: the link's changes reached the copy.
    drop(paused);
    let back = std::time::Instant::now();
    let deadline = back + std::time::Duration::from_secs(20);
    loop {
        let devices = phone.devices().expect("the phone lists what it keeps");
        if devices.workspaces.iter().any(|one| one.key == later) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the workspace made while the phone was off is not listed again: {devices:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let listed = back.elapsed();
    assert!(
        listed < std::time::Duration::from_secs(5),
        "the phone took {listed:?} to take the list up again"
    );

    // The person signs the phone into a further workspace of theirs, which it holds no copy of
    // yet: the login names it, beside the copy this phone keeps, and the enter that takes it in
    // runs next to the part while the device keeping it answers nothing.
    let place = tilo_device_identity::login::Place::here(tilo_api::calls::device_keys())
        .expect("the phone's login place");
    let mut login = tilo_device_identity::login::filed_entry(&place)
        .expect("the login the phone's ticket wrote");
    phone.stop().expect("the phone's daemon stops");
    let further = server.host.create("Further");
    let on_the_list = person_list::listing(&further, "Further", None);
    let writing =
        person_workspace::apply_actions_on(&workspaces, &own, IDENTITY_LIST, on_the_list, None);
    server.runtime.block_on(writing).unwrap();
    login.workspace.clone_from(&further);
    login.workspace_name = Some("Further".to_owned());
    tilo_device_identity::login::file_entry(&place, &login)
        .expect("the phone's login names the further workspace");
    let paused = server.host.pause();
    let phone = tilo_runtime::in_process::Device::start(&support::profile())
        .expect("the phone's daemon starts without its host");
    // The first reading may wait for the part to start, which opens the copies kept here: never
    // for the host, and never for the enter its login runs.
    let asked = std::time::Instant::now();
    let devices = phone.devices().expect("the phone lists the copy it keeps");
    let first = asked.elapsed();
    assert!(
        devices
            .workspaces
            .iter()
            .any(|held| held.key == server.workspace),
        "the phone lists the workspace it keeps while its login's enter runs: {devices:?}"
    );
    assert!(
        first < std::time::Duration::from_secs(3),
        "the list waited {first:?} on the host or the enter"
    );
    let asked = std::time::Instant::now();
    phone.devices().expect("the phone lists what it keeps");
    let again = asked.elapsed();
    assert!(
        again < std::time::Duration::from_millis(250),
        "a reading of what the phone keeps took {again:?} while the enter runs"
    );

    // The host answers: the enter takes the workspace the login named in, and the phone's window
    // joins it, which only a copy kept here lets it do.
    drop(paused);
    support::until("the phone takes in the workspace its login named", || {
        let connection = phone
            .window_connection("so.tilo.phone", &further)
            .map_err(|error| format!("{error:#}"))?;
        drop(connection);
        Ok(())
    });

    phone.stop().expect("the phone's daemon stops");
    drop(laptop);
}
