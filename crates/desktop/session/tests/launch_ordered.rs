//! A launch the device's daemon decided for a caller of its own, an agent's or an action's, and
//! ordered of the person's session, opens its window in the tab the shell places for it as that
//! launch: the window's start takes the order the session holds and asks the daemon for no
//! second decision of the same window.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion, and the session outlives every call \
              made into it"
)]

use std::fs;
use std::rc::Rc;
use std::sync::Arc;

use runtime_collab::wire::shell::{HostEntry, HostKind, OrderCommand};
use tilo_desktop_search::providers::host_apps::HostAppEntry;
use tilo_session::apps::Apps;
use tilo_session::daemon_fixture::TestDaemon;
use tilo_session::{AppActions, AppLists, Launches, Lists, Options};

/// The machine's own app the daemon orders, by its desktop entry's id.
const PROBE: &str = "org.example.Probe";

#[test]
fn a_window_the_daemon_ordered_starts_as_that_order() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = tilo_test_env::TestHome::new().unwrap();
    let records = home.home().join("records");
    let applications = home.data().join("applications");
    fs::create_dir_all(&applications).unwrap();
    let program = home.home().join("probe");
    tilo_test_env::script(&program, "#!/bin/sh\nexit 0\n").unwrap();
    fs::write(
        applications.join(format!("{PROBE}.desktop")),
        format!(
            "[Desktop Entry]\nType=Application\nName=Probe\nExec={} %f\n",
            program.display()
        ),
    )
    .unwrap();
    desktop_entry::cache::invalidate();
    let launcher = tilo_test_env::stand_in(
        home.home().join("tilo-launcher"),
        &format!(
            "printf '%s\\n' \"$*\" >> '{records}'\nhold\n",
            records = records.display()
        ),
    )
    .unwrap();

    let mut environment = tilo_app_launch::SessionEnvironment::from_process();
    environment.wayland_socket = Some(home.runtime().join("wayland-7"));
    let apps = Rc::new(Apps::with_launcher(
        environment,
        None,
        Some(launcher.path().to_owned()),
    ));
    let (daemon, orders) = TestDaemon::ordering();
    let mut session = crate::common::headless(Options {
        collab: false,
        shell_link: Some(daemon.shell_link()),
        shell_daemon: Some(Box::new(daemon)),
        lists: Lists::fixed(AppLists {
            host_apps: vec![HostAppEntry {
                desktop_id: PROBE.into(),
                name: "Probe".into(),
                ..HostAppEntry::default()
            }],
            ..AppLists::default()
        }),
        apps: Some(Rc::clone(&apps) as Rc<dyn AppActions>),
        launch: Some(Rc::clone(&apps)),
        launches: Arc::new(Launches::default()),
        ..Options::default()
    });
    let front = crate::common::wait_for(&mut session, "a workspace is in front", |session| {
        session.handle().read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
    });

    // The daemon decides a launch of the probe for a caller of its own and orders it of the
    // session: the shell places its window, and the window starts.
    orders.order(
        PROBE,
        &front,
        OrderCommand::Host {
            kind: HostKind::System,
            entry: HostEntry::Desktop {
                id: PROBE.to_owned(),
                files: Vec::new(),
                urls: Vec::new(),
                new_window: false,
            },
        },
    );
    crate::common::wait_for(&mut session, "the ordered window starts", |_| {
        records.exists().then_some(())
    });
    let asked = orders.asked_for(PROBE);
    assert!(
        asked.is_empty(),
        "the window the shell placed took the order the session held, and the daemon was asked \
         to decide it again: {asked:?}"
    );
}
