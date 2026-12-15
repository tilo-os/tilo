use super::*;
use crate::daemon_fixture::TestDaemon;
use crate::launches::Decision;
use std::sync::Arc;
use tilo_broker_core::services::LauncherServices as _;
use tilo_test_env::SpawnUnderEnvLock as _;

const APP: &str = "so.tilo.browser";
const WORKSPACE: &str = "workspace-browser";
const TAB: u64 = 35;

fn window() -> LaunchAsk {
    LaunchAsk {
        window: Some(TAB),
        ..LaunchAsk::package(APP, WORKSPACE)
    }
}

/// Only an unambiguous package window asked for as the person can use ordinary adoption.
#[test]
fn a_visitor_or_delegated_order_cannot_become_the_persons_launch() {
    let daemon = TestDaemon::deciding();
    let shell = daemon.shell_client();
    let ask = window();
    let decided = tilo_rt::block_on(shell.launch(ask.clone()))
        .unwrap()
        .unwrap();
    assert!(Ordinary::of(&ask, &decided).is_some());
    for other in [
        LaunchAsk {
            visitor: true,
            ..window()
        },
        LaunchAsk {
            member: Some("agent".to_owned()),
            ..window()
        },
        LaunchAsk {
            windowless: true,
            ..window()
        },
        LaunchAsk {
            kind: LaunchKind::Hosted,
            ..window()
        },
        LaunchAsk {
            workspace: "other".to_owned(),
            ..window()
        },
        LaunchAsk {
            window: None,
            ..window()
        },
        LaunchAsk {
            window: Some(36),
            ..window()
        },
    ] {
        assert!(Ordinary::of(&other, &decided).is_none());
    }
    let mut visitor = decided.clone();
    let OrderCommand::Package(command) = &mut visitor.command else {
        panic!("the test daemon ordered no package")
    };
    command.visitor = true;
    assert!(Ordinary::of(&ask, &visitor).is_none());
    let mut decisions = Decisions::default();
    let external = decisions.keep(decided, None, false);
    assert!(
        decisions
            .issued
            .get(&external.ticket)
            .unwrap()
            .ordinary
            .is_none()
    );
}

/// Start the shell on the first daemon, with a second one ready to answer its next link.
fn following(
    first: &TestDaemon,
    path: &std::path::Path,
) -> Result<ShellClient, Box<dyn std::error::Error>> {
    let stream = std::os::unix::net::UnixStream::from(first.shell_link());
    stream.set_nonblocking(true)?;
    // The link's reader must keep running while this test opens windows.
    let (shell, end) = tilo_rt::app().block_on(async move {
        std::io::Result::Ok(ShellClient::open(
            tokio::net::UnixStream::from_std(stream)?,
            tilo_action_calls::serve,
        ))
    })??;
    shell.following(end, path.to_owned(), None);
    Ok(shell)
}

fn relink(
    shell: &ShellClient,
    listener: &std::os::unix::net::UnixListener,
    second: &TestDaemon,
) -> std::io::Result<()> {
    use std::io::BufRead as _;
    listener.set_nonblocking(true)?;
    shell
        .for_generation(0)
        .ok_or(std::io::ErrorKind::NotConnected)?
        .end();
    let (asking, _) = tilo_test_env::wait_for("the shell asks for its next link", || {
        listener.accept().ok()
    });
    asking.set_read_timeout(Some(tilo_test_env::hang_bound()))?;
    let mut request = String::new();
    std::io::BufReader::new(&asking).read_line(&mut request)?;
    if !request.contains(runtime_collab::wire::shell::SHELL_LINK) {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    runtime_portal::fd_transport::send_with_fd(&asking, b"{}", second.shell_link())?;
    tilo_test_env::wait_for("the second daemon answers", || shell.for_generation(1));
    Ok(())
}

fn decide_ahead(launches: &Arc<Launches>) {
    launches.decide_ahead(WORKSPACE);
    tilo_test_env::wait_until("a launch ready for the person", || {
        launches.decided_ahead() == 1
    });
}

fn cached_launch(launches: &Arc<Launches>) -> Result<Decision, String> {
    launches.watching(crate::lists::Lists::fixed(crate::lists::AppLists {
        launchable: vec![tilo_broker_core::services::LaunchableApplication {
            package_id: APP.to_owned(),
            display_name: APP.to_owned(),
            unconfined: false,
            offers: Vec::new(),
            capabilities: Vec::new(),
            surface: None,
        }],
        ..crate::lists::AppLists::default()
    }));
    decide_ahead(launches);
    launches.order(window())
}

/// Two real shell links issue the same ticket number. Only the new decision can vouch for
/// the still-running process, and a late end from the first link cannot retire it.
#[test]
fn a_live_package_needs_a_new_decision_after_the_daemon_restarts() {
    let first = TestDaemon::deciding();
    let second = TestDaemon::deciding();
    let home = tilo_test_env::runtime_tempdir().unwrap();
    let socket = home.path().join("daemon");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let shell = following(&first, &socket).expect("the first daemon's link");
    let launches = Arc::new(Launches::default());
    launches.link(shell.clone());
    let Decision::Ordered(order) = cached_launch(&launches).expect("a decision on the window")
    else {
        panic!("the first launch should take the decision made ahead")
    };
    assert!(
        tilo_rt::block_on(launches.recorded_ticket(0, order.ticket))
            .unwrap()
            .is_none()
    );
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn_locked()
        .unwrap();
    let pid = child.id();
    launches.started(pid, APP, WORKSPACE, true);
    launches.started_as(order.ticket, pid);
    let old = launches
        .authenticated_launch(pid, APP, WORKSPACE, None)
        .unwrap()
        .unwrap()
        .launch_ticket
        .unwrap();
    assert_eq!(old, order.ticket);
    let (_, first_number) = tilo_rt::block_on(launches.recorded_ticket(0, old))
        .unwrap()
        .unwrap();
    assert_eq!(launches.recoverable_window(pid, APP, WORKSPACE), Some(TAB));
    assert_eq!(launches.recoverable_window(pid, APP, "other"), None);
    // One decision waiting to be taken and a window already queued must both expire.
    launches.window(APP, WORKSPACE, 47, Some(pid));
    let mut other = window();
    other.window = Some(47);
    other.open = Some("tilo://record".to_owned());
    let _ = launches.order(other).unwrap();
    tilo_test_env::wait_for("an answer queued for the loop", || {
        launches.waiting().then_some(())
    });
    decide_ahead(&launches);
    relink(&shell, &listener, &second).expect("the second daemon answers with its link");
    assert!(launches.take_decided().pop().unwrap().1.is_err());
    assert!(launches.ticket_of(pid).is_none());
    assert_eq!(
        launches.decided_ahead(),
        0,
        "the old daemon's unused decisions expired"
    );
    assert!(launches.decisions_on(0).is_none());
    for (generation, app, workspace, instance) in [
        (0, APP, WORKSPACE, TAB),
        (1, APP, WORKSPACE, 47),
        (1, "so.tilo.notes", WORKSPACE, TAB),
        (1, APP, "other", TAB),
    ] {
        assert!(
            tilo_rt::block_on(launches.readopt_window(generation, pid, app, workspace, instance))
                .unwrap()
                .is_err()
        );
    }
    tilo_rt::block_on(launches.readopt_window(1, pid, APP, WORKSPACE, TAB))
        .unwrap()
        .unwrap();
    let fresh = launches.ticket_of(pid).unwrap();
    assert_ne!(fresh, old);
    launches.let_go(old, "a late end from the first link");
    assert!(
        tilo_rt::block_on(launches.recorded_ticket(1, old))
            .unwrap()
            .is_none()
    );
    let (_, second_number) = tilo_rt::block_on(launches.recorded_ticket(1, fresh))
        .unwrap()
        .unwrap();
    assert_eq!(
        first_number, second_number,
        "the daemon reused its ticket number"
    );
    assert!(
        launches
            .authenticated_launch(std::process::id(), APP, WORKSPACE, Some(47))
            .unwrap()
            .is_none()
    );
    child.kill().ok();
    child.wait().unwrap();
    assert_eq!(launches.recoverable_window(pid, APP, WORKSPACE), None);
    shell.end();
}
