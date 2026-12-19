//! A tap before an automatic install finishes must leave the person in control.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

tilo_automerge_isolate::test_worker!();

#[path = "common/carried.rs"]
mod carried;
mod server;
mod support;

use tilo_runtime::device::package_runs::verified_payload;
use ui::headless::Driver;

const COUNTER: &str = "so.tilo.lang.counter";

#[test]
fn an_early_tap_stays_in_the_workspace_until_a_fresh_tap() {
    let (_home, server) = server::for_phone();
    server::serving_tilolang(&server);
    let scratch = tempfile::tempdir().unwrap();
    let counter = server::built("counter", scratch.path()).tapp;
    carried::declare();
    let laptop = server::laptop(&server);
    let phone = tilo_phone::files().unwrap();
    let ticket = laptop.ticket();
    phone
        .ask(move |device| device.log_in(&ticket, "Pixel"))
        .unwrap()
        .unwrap();
    support::until("the phone holds its workspaces", || {
        let devices = phone
            .ask(|device| device.devices())?
            .map_err(|error| error.to_string())?;
        let holds = |key: &str| {
            devices
                .workspaces
                .iter()
                .any(|workspace| workspace.key == key)
        };
        (holds(&server.workspace) && holds(&server.own()))
            .then_some(())
            .ok_or_else(|| "still joining".to_owned())
    });
    tilo_phone::start().unwrap();
    let app = ui::mount::spec(tilo_phone::mount())
        .build_window(&ui::launch::LaunchArgs::component())
        .unwrap();
    let mut window = Driver::showing(app, (390, 900));
    window.note_person_input(true);
    tap(&mut window, server::WORKSPACE_NAME);
    shown(&mut window, "Apps");

    // Another writer holds this disposable phone's store. Reads and the host's
    // normal signed install proceed, but the phone cannot commit the package yet.
    let store = package_store::PackageStore::from_env().unwrap();
    std::fs::create_dir_all(store.layout().root()).unwrap();
    let writer = tilo_runtime::device::packages::hold_installs_at(&store).unwrap();
    server.install(&counter);
    support::until("the device lists the signed workspace package", || {
        let workspace = server.workspace.clone();
        let apps = phone
            .ask(move |device| device.apps(&workspace))?
            .map_err(|error| error.to_string())?;
        apps.iter()
            .any(|app| app.key == COUNTER && app.pending.is_none())
            .then_some(())
            .ok_or_else(|| "no release".to_owned())
    });

    shown(&mut window, "Counter");
    assert!(verified_payload(COUNTER).is_err());
    tap(&mut window, "Counter");
    assert_row(&mut window, "Counter", "Couldn’t open on this phone.");
    assert!(verified_payload(COUNTER).is_err());

    drop(writer);
    support::until("Counter arrives without a second request", || {
        verified_payload(COUNTER)
    });

    shown(&mut window, "Counter");
    tap(&mut window, "Counter");
    shown(&mut window, "Count");
    shown(&mut window, "0");
    tap(&mut window, "Increment");
    shown(&mut window, "1");
    drop(window);
    drop(laptop);
}

fn assert_row(window: &mut Driver, name: &str, message: &str) {
    let rect = shown(window, name);
    let tree = window.inspection();
    let row = tree
        .root
        .nodes()
        .into_iter()
        .filter(|node| near(&node.rect, &rect))
        .filter_map(|node| node.semantics.as_ref())
        .find(|row| row.name.as_deref() == Some(name))
        .unwrap();
    assert_eq!(row.description.as_deref(), Some(message));
}

fn tap(window: &mut Driver, name: &str) {
    let [x, y, w, h] = shown(window, name);
    window.tap_at(x + w / 2.0, y + h / 2.0);
}

fn near(one: &[f64; 4], other: &[f64; 4]) -> bool {
    one.iter().zip(other).all(|(a, b)| (a - b).abs() < 0.5)
}

fn shown(window: &mut Driver, name: &str) -> [f64; 4] {
    let mut last = None;
    support::until(&format!("the phone shows {name}"), || {
        for _ in 0..4 {
            let _ = window.poll_frame();
            window.relayout();
        }
        let now = window
            .inspection()
            .root
            .nodes()
            .into_iter()
            .find_map(|node| {
                let [x, y, w, h] = node.rect;
                (w > 0.0
                    && h > 0.0
                    && (0.0..390.0).contains(&(x + w / 2.0))
                    && (0.0..900.0).contains(&(y + h / 2.0))
                    && node.semantics.as_ref()?.name.as_deref() == Some(name))
                .then_some(node.rect)
            });
        if let Some(rect) = now
            && last.as_ref().is_some_and(|before| near(&rect, before))
        {
            return Ok(rect);
        }
        last = now;

        if now.is_none() && name == "Counter" {
            window.hover_at(206.0, 500.0);
            window.scroll(0.0, -2.0);
        }
        Err("the control is missing or moving".to_owned())
    })
}
