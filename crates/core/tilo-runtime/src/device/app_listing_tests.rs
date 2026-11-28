//! A device that serves its person keeps the workspaces its logins enter: the workspaces the
//! ticket entered are held by the person's part here, and its list reads them without the
//! person's part starting again.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use test_server::Server;

use crate::in_process::Device;

/// Ask `read` until it answers `Ok`, up to a minute: what it answered last is the failure.
fn until<T>(what: &str, mut read: impl FnMut() -> Result<T, String>) -> T {
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(60))
        .expect("a minute from now is on the clock");
    loop {
        match read() {
            Ok(value) => return value,
            Err(last) if Instant::now() > deadline => panic!("{what}: {last}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one login into a second workspace, and the part that keeps it, read top to bottom"
)]
fn a_running_device_keeps_the_workspace_its_login_enters() {
    use tilo_actions::remote::{
        ActionProvider as _, Caller, InvokeArgument, InvokeRequest, ReceiptStatus,
        RemoteActionTarget,
    };
    use tilo_device_identity::login::{LOG_IN, PROVIDER, RESOURCE};

    let mut home = tilo_test_env::AndroidHome::new().expect("the phone's home");
    let server = Server::start();
    home.env().set("TILO_RELAY", server.relay_url());
    let laptop = crate::device::issuing::test_support::Issuing::start(
        server.runtime.handle(),
        &server.person,
        server.entry(),
        server.workspaces(),
    )
    .expect("the laptop's ticket and endpoint are made");
    let profile = tilo_machine::account_daemon_profile().expect("the phone keeps a daemon");
    let mut phone = Device::start(&profile).expect("the phone's daemon");
    phone
        .log_in(&laptop.ticket(), "Pixel")
        .expect("the phone redeems the ticket its person's laptop printed");
    until("the phone lists the workspace it joined", || {
        let devices = phone.devices().map_err(|error| format!("{error:#}"))?;
        if devices
            .workspaces
            .iter()
            .any(|workspace| workspace.key == server.workspace)
        {
            Ok(())
        } else {
            Err(format!("{devices:?}"))
        }
    });

    // A second workspace of the person's, the laptop lets a device into now, while the phone's
    // person's part serves.
    let garage = server.host.create("Garage");
    let issuer = crate::device::issuing::test_support::Issuing::start(
        server.runtime.handle(),
        &server.person,
        server.entry_of(&garage, "Garage"),
        server.workspaces(),
    )
    .expect("the laptop's ticket and endpoint are made");
    let part = phone
        .services(Duration::from_secs(30))
        .expect("the phone's person's part serves");
    let serving = Arc::clone(&part);
    // The login a session's sign-in reaches the device's own actions with, answered by them
    // exactly as `devices#logIn` is.
    let keys = tilo_api::calls::device_keys();
    let key = tilo_device_identity::persist::read_device_key(&keys.device_privkey)
        .expect("the phone's device key, which its daemon took");
    let answers = crate::device::unclaimed::DeviceOnly::at(
        key,
        tilo_device_identity::login::Place::here(keys).expect("the phone's login"),
        profile,
        crate::device::services::this_account_uid(),
    );
    answers.serving(&part);
    let invocation = tilo_actions::InvocationId::new();
    let request = InvokeRequest {
        on_behalf_of: None,
        invocation,
        target: RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(RESOURCE, LOG_IN),
        },
        argument: InvokeArgument::Json(
            serde_json::json!({"ticket": issuer.ticket(), "agent": "tilo"})
                .as_object()
                .cloned()
                .expect("the login's arguments"),
        ),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
        asks: false,
    };
    let receipt = answers
        .invoke(&Caller::local_system(), request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    assert!(
        matches!(
            receipt,
            Some(Ok(ref receipt)) if matches!(receipt.status, ReceiptStatus::Accepted)
        ),
        "the device's own actions take the login: {receipt:?}"
    );
    // The device's own actions ran the login: what it became, or why it did not.
    let answered = tilo_test_env::wait_for("the login's answer", || {
        match tilo_actions::remote::ActionProvider::observe(
            &answers,
            &Caller::local_system(),
            &invocation,
        ) {
            Some(state)
                if !matches!(
                    state.update,
                    tilo_actions::InvocationUpdate::Accepted { .. }
                ) =>
            {
                Some(state)
            }
            _ => None,
        }
    });
    assert!(
        matches!(
            answered.update,
            tilo_actions::InvocationUpdate::Succeeded { .. }
        ),
        "the device's own actions ran the login: {answered:?}"
    );
    until(
        "the person's part lists the workspace its login entered, without starting again",
        || {
            let devices = phone.devices().map_err(|error| format!("{error:#}"))?;
            if devices
                .workspaces
                .iter()
                .any(|workspace| workspace.key == garage)
            {
                Ok(())
            } else {
                let reading = Arc::clone(&serving);
                let held = crate::device::workspaces::block_on_owned(async move {
                    reading.workspaces().ids().await
                });
                Err(format!(
                    "{devices:?}; the part serving {} holds {held:?}",
                    serving.serves_person()
                ))
            }
        },
    );
    let holds = phone
        .services(Duration::from_secs(30))
        .expect("the person's part still serves");
    assert!(
        Arc::ptr_eq(&part, &holds),
        "the person's part did not start again for the login"
    );
    phone.stop().expect("the phone's daemon stops");
    drop(issuer);
}
