//! The device's one launcher: the daemon decides and records every launch, and its executor (the
//! daemon itself, or the seat's shell) only starts it.

use super::*;
use runtime_collab::wire::shell::{HostEntry, HostKind, LaunchAsk, LaunchOrder, OrderCommand};
use tilo_app_host::shell::ShellLauncher as _;

/// A pidfd pinning `child`, as the seat's shell hands the daemon one for a process it started.
fn pinned(child: &std::process::Child) -> runtime_portal::descriptors::Owned {
    use std::os::fd::FromRawFd as _;
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor or -1; the child is
    // not reaped, so its pid still names it.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) };
    let fd = i32::try_from(raw)
        .ok()
        .filter(|fd| *fd >= 0)
        .expect("pidfd_open");
    // SAFETY: pidfd_open returned a new descriptor nothing else owns.
    runtime_portal::descriptors::Owned::from(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// The orders waiting for the seat's shell now, without waiting for one.
fn orders_now(launcher: &DeviceLauncher) -> Vec<LaunchOrder> {
    tilo_rt::app().handle().block_on(async {
        tokio::time::timeout(Duration::from_millis(50), launcher.orders())
            .await
            .unwrap_or_default()
    })
}

fn desktop(id: &str) -> HostEntry {
    HostEntry::Desktop {
        id: id.to_owned(),
        files: Vec::new(),
        urls: Vec::new(),
        new_window: false,
    }
}

/// A window is not a grant to use the owner's sign-ins. Losing this launch,
/// its registered process or its workspace invalidates the check immediately.
#[test]
fn only_the_current_persons_browser_launch_can_reach_the_login_service() {
    use tilo_app_id::apps::BROWSER;

    let (_temp, root) = canonical_temp();
    let mut store = Store::new(&root);
    store.install(
        BROWSER,
        &manifest(BROWSER, "gui", ""),
        &[("probe", b"binary")],
    );
    let apps = Arc::new(installed(&store, &root, Vec::new()).ordering_of_the_seat());
    let grants: Arc<dyn LaunchGrantsSource> = Arc::new(Granted::new(Vec::new()));
    apps.keep_launch_grants(&grants);
    apps.sign_launches_with(super::super::attested::test_signer());
    let launcher = DeviceLauncher(Arc::clone(&apps));
    let mut ask = LaunchAsk::package(BROWSER, WORKSPACE);
    ask.window = Some(7);
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn_locked()
        .unwrap();
    let pid = child.id();
    let start = |request| {
        let ticket = launcher.launch(request).unwrap().ticket;
        assert!(!apps.has_browser_window(ticket, WORKSPACE, pid));
        launcher.started(ticket, pid, None, pinned(&child)).unwrap();
        ticket
    };
    let owns = |ticket| apps.has_browser_window(ticket, WORKSPACE, pid);
    let visitor = owns(start(LaunchAsk {
        visitor: true,
        ..ask.clone()
    }));
    let zero = owns(start(LaunchAsk {
        window: Some(0),
        ..ask.clone()
    }));
    let delegated = owns(start(LaunchAsk {
        member: Some("operator".into()),
        ..ask.clone()
    }));
    let first = start(ask.clone());
    let permitted = owns(first);
    let next = start(ask);
    let superseded = owns(first);
    let current = owns(next);
    let elsewhere = apps.has_browser_window(next, "different", pid);
    drop(grants);
    let revoked = owns(next);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!visitor, "a visitor opened the person's login service");
    assert!(!zero, "no window was assigned");
    assert!(!delegated);
    assert!(permitted && current);
    assert!(!superseded);
    assert!(!elsewhere);
    assert!(!revoked);
    assert!(!owns(next));
}

/// Use a separate process for the signed Browser fixture: its package
/// surface is registered for the lifetime of the test daemon.
#[test]
fn retained_pages_require_the_same_live_browser_launcher_after_adoption() {
    use runtime_collab::wire::shell::{Adopt, LaunchKind};
    use tilo_app_id::apps::BROWSER;

    const CHILD: &str = "TILO_TEST_PAGE_TICKET";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                concat!(
                    "apps::tests::executor_tests::",
                    "retained_pages_require_the_same_live_browser_launcher_after_adoption"
                ),
            ])
            .env(CHILD, "1")
            .output_locked()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{result:?}"
        );
        return;
    }
    let (_temp, root) = canonical_temp();
    let mut store = Store::new(&root);
    let installed = store.install(
        BROWSER,
        &manifest(
            BROWSER,
            "gui",
            "runtime = \"tilolang/1.0.0\"\n[capabilities]\nrequired = [\"webview\"]\n",
        ),
        &[
            ("probe", b"binary"),
            ("app.wasm", b"module"),
            (
                "surface.json",
                br#"{"resources":[{"kind":"tl.so.tilo.browser.Page","label":"Page","version":1}]}"#,
            ),
        ],
    );
    let launcher = || {
        DeviceLauncher(Arc::new(
            apps(&store, &root, Vec::new()).ordering_of_the_seat(),
        ))
    };
    let first = launcher();
    let mut ask = LaunchAsk::package(BROWSER, WORKSPACE);
    ask.window = Some(7);
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn_locked()
        .unwrap();
    let pid = child.id();
    for invalid in [
        LaunchAsk {
            visitor: true,
            ..ask.clone()
        },
        LaunchAsk {
            member: Some("agent".into()),
            ..ask.clone()
        },
    ] {
        let ticket = first.launch(invalid).unwrap().ticket;
        first.started(ticket, pid, None, pinned(&child)).unwrap();
        assert!(first.page_launch(ticket).is_err());
    }
    let ticket = first.launch(ask).unwrap().ticket;
    assert!(first.page_launch(ticket).is_err());
    first.started(ticket, pid, None, pinned(&child)).unwrap();
    let proof = first.page_launch(ticket).expect("the shell's own Browser");
    assert!(proof.process.is(pid, proof.started));
    assert_eq!((proof.workspace.as_str(), proof.window), (WORKSPACE, 7));
    let second = launcher();
    let adopted = second
        .adopt(
            Adopt {
                app: BROWSER.into(),
                workspace: WORKSPACE.into(),
                kind: LaunchKind::Package,
                window: Some(7),
                windowless: false,
                pid,
                process: 0,
            },
            pinned(&child),
        )
        .unwrap();
    let resumed = second
        .page_launch(adopted)
        .expect("same signed package and launcher");
    assert_eq!(resumed.started, proof.started);
    assert_eq!(resumed.process.pid(), pid);
    std::fs::write(installed.payload_root.join("surface.json"), b"changed").unwrap();
    assert!(second.page_launch(adopted).is_err());
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!proof.process.alive());
    assert!(!resumed.process.alive());
    assert!(first.page_launch(ticket).is_err());
}

// The daemon decides and records every launch before a process of it exists, and a connection is
// admitted by the record alone. The person's own launches are started by their shell, by the
// order the daemon answers. One the daemon makes for an app or an agent that shows a window is
// ordered of the seat's shell where the daemon runs as the device's own account, and started by
// the daemon itself where it runs as the person. Either way the launch is the daemon's: a refused
// one starts nothing, a package is never started as the machine's own program, and only the
// process the shell reported holds the ticket.
tilo_test_env::scenario! {
    fn the_daemon_decides_every_launch_and_its_executor_only_starts_it;

    phase a_window_is_ordered_of_the_seat_and_admitted_once_its_process_runs;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        let installed =
            store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let apps = Arc::new(
            apps(&store, &root, vec![root.join("missing/tilo-launcher")]).ordering_of_the_seat(),
        );
        let launcher = DeviceLauncher(Arc::clone(&apps));
        let mut ask = LaunchAsk::package(VIEWER, WORKSPACE);
        ask.window = Some(7);
        let ticket = apps.launch_asked(&ask).unwrap();
        assert_eq!(apps.tickets.kind(ticket), Some(executor::Kind::Package));
        assert!(
            apps.launched.0.lock().unwrap().is_empty(),
            "the daemon starts no window process itself"
        );
        assert_eq!(launcher.admitted(ticket), None, "no process holds the launch yet");
        let orders = orders_now(&launcher);
        let [order] = orders.as_slice() else {
            panic!("one order for the one launch: {orders:?}");
        };
        assert_eq!(
            (order.ticket, order.app.as_str(), order.window),
            (ticket, VIEWER, Some(7))
        );
        let OrderCommand::Package(command) = &order.command else {
            panic!("a package's order is a package's command: {order:?}");
        };
        assert_eq!(command.manifest, installed.manifest_path);
        assert_eq!(command.payload_root, installed.payload_root);
        assert_eq!(command.package_hash, installed.package_id_hex);

        let mut child = std::process::Command::new("sleep").arg("30").spawn_locked().unwrap();
        launcher.started(ticket, child.id(), None, pinned(&child)).unwrap();
        let admitted = launcher
            .admitted(ticket)
            .expect("the started launch is admitted");
        assert_eq!(
            (admitted.app.as_str(), admitted.workspace.as_str(), admitted.window),
            (VIEWER, WORKSPACE, Some(7))
        );
        let again = launcher
            .started(ticket, child.id(), None, pinned(&child))
            .unwrap_err();
        assert!(again.contains("started already"), "{again}");
        let unknown = launcher
            .started(ticket + 100, child.id(), None, pinned(&child))
            .unwrap_err();
        assert!(unknown.contains("was ordered"), "{unknown}");
        // The launch is the daemon's on the device's own endpoint too, not only by the ticket
        // its shell vouches it with: the process is the app wherever it connects.
        assert_eq!(
            apps.attested(child.id()),
            Some((VIEWER.to_owned(), WORKSPACE.to_owned())),
            "a launch the seat started is the app the daemon serves"
        );
        assert_eq!(apps.launched.ticket(child.id()), Some(ticket));
        assert!(!apps.has_browser_window(ticket, WORKSPACE, child.id()));

        child.kill().unwrap();
        child.wait().unwrap();
        let ended = std::time::Instant::now();
        while launcher.admitted(ticket).is_some() {
            assert!(
                ended.elapsed() < Duration::from_secs(5),
                "an ended launch is forgotten"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        while apps.attested(child.id()).is_some() {
            assert!(
                ended.elapsed() < Duration::from_secs(5),
                "an ended launch is no app on the device's endpoint"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    phase browser_logins_require_the_exact_running_window;
    {
        use tilo_app_id::apps::BROWSER;
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(BROWSER, &manifest(BROWSER, "gui", ""), &[("probe", b"binary")]);
        let apps = Arc::new(apps(&store, &root, Vec::new()).ordering_of_the_seat());
        let launcher = DeviceLauncher(Arc::clone(&apps));
        let mut ask = LaunchAsk::package(BROWSER, WORKSPACE);
        ask.window = Some(7);
        let ticket = launcher.launch(ask).unwrap().ticket;
        let mut child = std::process::Command::new("sleep").arg("30").spawn_locked().unwrap();
        let pid = child.id();
        assert!(!apps.has_browser_window(ticket, WORKSPACE, pid));
        launcher.started(ticket, pid, None, pinned(&child)).unwrap();
        assert!(apps.has_browser_window(ticket, WORKSPACE, pid));
        assert!(!apps.has_browser_window(ticket, "another workspace", pid));
        assert!(!apps.has_browser_window(ticket, WORKSPACE, std::process::id()));
        assert!(!apps.has_browser_window(ticket.wrapping_add(1), WORKSPACE, pid));
        child.kill().unwrap();
        child.wait().unwrap();
        tilo_test_env::wait_until("the window process to be forgotten", || {
            !apps.has_browser_window(ticket, WORKSPACE, pid)
        });
    }

    phase a_window_is_started_here_by_a_daemon_of_the_persons_own_account;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let display = root.join("wayland-0");
        std::fs::write(&display, b"").unwrap();
        let mut environment = tilo_test_env::ScopedEnv::new();
        environment.set("WAYLAND_DISPLAY", &display);
        let stand_in = tilo_test_env::stand_in(root.join("tilo-launcher"), "hold\n").unwrap();
        let apps = Arc::new(apps(&store, &root, vec![stand_in.path().to_owned()]));
        let launcher = DeviceLauncher(Arc::clone(&apps));
        let ticket = apps.launch_asked(&LaunchAsk::package(VIEWER, WORKSPACE)).unwrap();
        assert!(orders_now(&launcher).is_empty(), "nothing is ordered of a seat");
        let pids: Vec<u32> = apps.launched.0.lock().unwrap().keys().copied().collect();
        let [pid] = pids.as_slice() else {
            panic!("one process for the one launch: {pids:?}");
        };
        assert_eq!(apps.launched.ticket(*pid), Some(ticket));
        assert_eq!(
            launcher.admitted(ticket).map(|launch| launch.app),
            Some(VIEWER.to_owned())
        );
        drop(stand_in);
        tilo_test_env::wait_until("the local window to be reaped", || {
            apps.launched.ticket(*pid).is_none()
        });
    }

    phase a_refused_launch_never_starts_a_process;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        store.install(
            "so.tilo.tool",
            &manifest("so.tilo.tool", "cli", ""),
            &[("probe", b"binary")],
        );
        // A launcher that would leave a mark had anything started it.
        let started = root.join("started");
        let stand_in = tilo_test_env::stand_in(
            root.join("tilo-launcher"),
            &format!("touch {}\n", started.display()),
        )
        .unwrap();
        for seat in [false, true] {
            let apps = apps(&store, &root, vec![stand_in.path().to_owned()]);
            let apps = Arc::new(if seat { apps.ordering_of_the_seat() } else { apps });
            let launcher = DeviceLauncher(Arc::clone(&apps));
            for (ask, why) in [
                (LaunchAsk::package("so.tilo.unknown", WORKSPACE), "not installed"),
                (LaunchAsk::package("so.tilo.tool", WORKSPACE), "no window"),
                (
                    LaunchAsk::package(VIEWER, "4f1d0f7a-9d0e-4c43-8d3b-2f6f7b8f3a21"),
                    "not served",
                ),
            ] {
                let error = launcher.launch(ask.clone()).unwrap_err();
                assert!(error.contains(why), "{error}");
                let error = apps.launch_asked(&ask).unwrap_err();
                assert!(error.contains(why), "{error}");
            }
            assert!(
                orders_now(&launcher).is_empty(),
                "a refused launch is ordered of no one"
            );
            assert!(apps.launched.0.lock().unwrap().is_empty());
        }
        assert!(!started.exists(), "a refused launch starts no process");
    }

    phase a_package_is_never_launched_as_the_machines_own_program;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let apps = Arc::new(apps(&store, &root, Vec::new()).ordering_of_the_seat());
        let launcher = DeviceLauncher(Arc::clone(&apps));
        let error = launcher
            .launch(LaunchAsk::host(HostKind::System, desktop(VIEWER), WORKSPACE))
            .unwrap_err();
        assert!(error.contains("starts only in its sandbox"), "{error}");
        // Nor under another name than the entry it starts.
        let mut renamed = LaunchAsk::host(HostKind::System, desktop("org.gnome.Calculator"), "");
        renamed.app = VIEWER.to_owned();
        assert!(launcher.launch(renamed).is_err());
        // An agent starts no program that runs unconfined as the person.
        let mut agents = LaunchAsk::host(HostKind::System, desktop("org.gnome.Calculator"), "");
        agents.member = Some("agent".to_owned());
        let error = launcher.launch(agents).unwrap_err();
        assert!(error.contains("only they start it"), "{error}");
        assert!(orders_now(&launcher).is_empty());

        // The machine's own app the person asks for is answered as the entry their shell starts.
        let order = launcher
            .launch(LaunchAsk::host(
                HostKind::System,
                desktop("org.gnome.Calculator"),
                "",
            ))
            .unwrap();
        assert_eq!(
            apps.tickets.kind(order.ticket),
            Some(executor::Kind::Host(HostKind::System))
        );
        assert!(
            matches!(
                order.command,
                OrderCommand::Host {
                    kind: HostKind::System,
                    entry: HostEntry::Desktop { .. },
                }
            ),
            "{order:?}"
        );
        assert!(orders_now(&launcher).is_empty(), "the shell's own ask is answered, not queued");
    }

    phase the_persons_own_launch_is_started_by_their_shell_in_either_shape;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        let installed =
            store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        for seat in [false, true] {
            let apps = apps(&store, &root, vec![root.join("missing/tilo-launcher")]);
            let apps = Arc::new(if seat { apps.ordering_of_the_seat() } else { apps });
            let launcher = DeviceLauncher(Arc::clone(&apps));
            let order = launcher.launch(LaunchAsk::package(VIEWER, WORKSPACE)).unwrap();
            let OrderCommand::Package(command) = &order.command else {
                panic!("a package's order is a package's command: {order:?}");
            };
            assert_eq!(command.package_hash, installed.package_id_hex);
            assert!(apps.launched.0.lock().unwrap().is_empty(), "the daemon started nothing");
            assert_eq!(launcher.admitted(order.ticket), None);
        }
    }

    // A tilolang app's run that shows nothing runs in the device's tilolang host, which the
    // shell hands it to: nothing is left for the shell to start, so the daemon holds the launch as
    // running once it decided it, and its ticket admits the run's one connection. An app
    // whose code runs in no tilolang host is refused one, and only a shell asks for one.
    phase a_hosted_run_is_running_once_decided_and_admits_one_connection;
    {
        const TL: &str = "so.tilo.hosted";
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        let package = format!(
            "[package]\nid = \"{TL}\"\nversion = \"0.1.0\"\nkind = \"app\"\n\
             runtime = \"tilo-runtime/2026.07\"\noptional-runtimes = [\"tilolang/1.0.0\"]\n\n\
             [publisher]\nidentity = \"ed25519:{}\"\nsignature = \"\"\n\n\
             [sandbox]\nnamespaces = [\"user\", \"pid\", \"uts\", \"ipc\", \"mount\", \"net\"]\n\
             seccomp = \"tilo-default\"\nlandlock = \"strict\"\n\n\
             [sandbox.net]\nmode = \"off\"\n\n\
             [entrypoint]\nbin = \"bin/tilolang-process\"\ntype = \"gui\"\n\
             runtime = \"tilolang/1.0.0\"\n",
            "00".repeat(32)
        );
        store.install(TL, &package, &[("app.wasm", b"module")]);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let mut environment = tilo_test_env::ScopedEnv::new();
        environment
            .remove("TILO_APPS_SYSTEM_DIR")
            .set("TILO_APPS_DATA_DIR", &store.root);
        let bundles = root.join("runtimes");
        for version in ["2026.07", "1.0.0"] {
            std::fs::create_dir_all(bundles.join(version)).unwrap();
            std::fs::write(bundles.join(version).join("bundle.toml"), "").unwrap();
        }
        environment.set("TILO_RUNTIME_BUNDLE_DIR", &bundles);
        assert!(
            crate::device::package_runs::runs_in_process(TL),
            "its payload carries the module its code is"
        );
        let hosted = |app: &str| {
            let mut ask = LaunchAsk::package(app, WORKSPACE);
            ask.kind = runtime_collab::wire::shell::LaunchKind::Hosted;
            ask.windowless = true;
            ask
        };
        for seat in [false, true] {
            let apps = apps(&store, &root, vec![root.join("missing/tilo-launcher")]);
            let apps = Arc::new(if seat { apps.ordering_of_the_seat() } else { apps });
            let launcher = DeviceLauncher(Arc::clone(&apps));
            let order = launcher.launch(hosted(TL)).unwrap();
            assert_eq!(order.command, OrderCommand::Hosted, "nothing for the shell to start");
            assert!(apps.launched.0.lock().unwrap().is_empty(), "the daemon started nothing");
            let admitted = launcher
                .admitted(order.ticket)
                .expect("the hosted run's connection is admitted at once");
            assert_eq!(
                (admitted.app.as_str(), admitted.workspace.as_str(), admitted.windowless),
                (TL, WORKSPACE, true)
            );
            assert_eq!(
                launcher.admitted(order.ticket),
                None,
                "its ticket admits one connection"
            );

            // The same package opened by an action that needs its window
            // must reach the seat, even though it can also run headlessly.
            if seat {
                let ticket = apps.start_running(TL, WORKSPACE, Shows::Window, None)
                    .unwrap().expect("a window launch ticket");
                let orders = orders_now(&launcher);
                let [window] = orders.as_slice() else {
                    panic!("expected one order for the window: {orders:?}");
                };
                assert_eq!((window.ticket, window.app.as_str()), (ticket, TL));
                assert!(!window.windowless);
                assert!(matches!(window.command, OrderCommand::Package(_)));
                assert_eq!(launcher.admitted(ticket), None);
            }

            let unhosted = launcher.launch(hosted(VIEWER)).unwrap_err();
            assert!(unhosted.contains("tilolang host"), "{unhosted}");
            let mut windowed = hosted(TL);
            windowed.windowless = false;
            assert!(launcher.launch(windowed).is_err(), "a hosted run shows nothing");
            let own = apps.launch_asked(&hosted(TL)).unwrap_err();
            assert!(own.contains("a shell hands"), "{own}");
        }
    }

    // What the shell sees become of a launch it started is kept on the daemon's record of it, and
    // its end forgets the launch; a process the shell holds already (a kept app it took back, a
    // window it draws itself) is decided as a launch and bound to it once.
    phase a_shells_launch_is_followed_to_its_end_and_a_held_process_is_adopted;
    {
        use runtime_collab::wire::shell::{Adopt, LaunchEnd, LaunchEvent, LaunchKind, MemoryTier};
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let apps = Arc::new(
            apps(&store, &root, vec![root.join("missing/tilo-launcher")]).ordering_of_the_seat(),
        );
        let launcher = DeviceLauncher(Arc::clone(&apps));
        let mut child = std::process::Command::new("sleep").arg("30").spawn_locked().unwrap();
        let adopt = Adopt {
            app: VIEWER.to_owned(),
            workspace: WORKSPACE.to_owned(),
            kind: LaunchKind::Package,
            window: Some(3),
            windowless: false,
            pid: child.id(),
            process: 0,
        };
        let ticket = launcher.adopt(adopt.clone(), pinned(&child)).unwrap();
        assert_eq!(
            launcher.admitted(ticket).map(|launch| launch.window),
            Some(Some(3)),
            "the adopted process holds its launch"
        );
        assert_eq!(
            launcher.adopt(adopt.clone(), pinned(&child)),
            Ok(ticket),
            "a process adopted again keeps its launch"
        );
        let mut unknown = adopt;
        unknown.app = "so.tilo.unknown".to_owned();
        assert!(launcher.adopt(unknown, pinned(&child)).is_err());

        let before = launcher
            .event(
                ticket + 100,
                LaunchEvent::Phase {
                    phase: "window".to_owned(),
                    after_ms: 1,
                },
            )
            .unwrap_err();
        assert!(before.contains("no launch"), "{before}");
        for event in [
            LaunchEvent::Phase {
                phase: "window".to_owned(),
                after_ms: 42,
            },
            LaunchEvent::Window { pid: 77 },
            LaunchEvent::Window { pid: 77 },
            LaunchEvent::Tier(MemoryTier::Background),
        ] {
            launcher.event(ticket, event).unwrap();
        }
        assert_eq!(
            apps.tickets.seen_of(ticket),
            Some(executor::Seen {
                phases: vec![("window".to_owned(), 42)],
                windows: vec![77],
                tier: Some(MemoryTier::Background),
            })
        );
        launcher
            .event(
                ticket,
                LaunchEvent::Ended(LaunchEnd {
                    code: Some(1),
                    signal: None,
                    memory: None,
                    stderr: vec!["it broke".to_owned()],
                    asked_to_end: false,
                }),
            )
            .unwrap();
        assert_eq!(launcher.admitted(ticket), None, "an ended launch is forgotten");
        child.kill().unwrap();
        child.wait().unwrap();

        // An order the shell never started ends all the same.
        let mut ask = LaunchAsk::package(VIEWER, WORKSPACE);
        ask.window = Some(4);
        let never = apps.launch_asked(&ask).unwrap();
        assert!(
            launcher
                .event(never, LaunchEvent::Window { pid: 1 })
                .is_err(),
            "nothing but its end is seen of an order not started"
        );
        launcher
            .event(
                never,
                LaunchEvent::Ended(LaunchEnd {
                    code: None,
                    signal: None,
                    memory: None,
                    stderr: vec!["its window showed already".to_owned()],
                    asked_to_end: false,
                }),
            )
            .unwrap();
        assert_eq!(apps.tickets.kind(never), None);
    }

    // A session's own surface is an app the system image ships, by the records compiled from that
    // image, and it runs the program that image installed for it: by path and by the hash its
    // signed package carries, never a process the session chose under the app's name.
    phase a_sessions_surface_runs_the_program_the_image_installed;
    {
        use runtime_collab::wire::shell::{Adopt, LaunchKind};
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        // The window menu's program, as the image installs it: the entry its signed payload holds,
        // and another image beside it for a process that is not that program.
        let program = std::fs::read("/bin/sleep").expect("a program on this machine");
        // Another build of the same program: it runs as long, and hashes otherwise.
        let other_image = [program.as_slice(), &[0]].concat();
        let installed = store.install(
            "so.tilo.window-menu",
            &manifest("so.tilo.window-menu", "gui", ""),
            &[("probe", &program), ("other", &other_image)],
        );
        // The payload a package runs is a program, as its install leaves it executable.
        {
            use std::os::unix::fs::PermissionsExt as _;
            for name in ["probe", "other"] {
                std::fs::set_permissions(
                    installed.payload_root.join(name),
                    std::fs::Permissions::from_mode(0o755),
                )
                .unwrap();
            }
        }
        let apps = Arc::new(
            apps(&store, &root, vec![root.join("missing/tilo-launcher")]).ordering_of_the_seat(),
        );
        let launcher = DeviceLauncher(Arc::clone(&apps));
        let surface = |app: &str, pid: u32| Adopt {
            app: app.to_owned(),
            workspace: String::new(),
            kind: LaunchKind::Session,
            window: None,
            windowless: false,
            pid,
            process: 0,
        };
        // An app the shell runs as no surface is refused before any program is looked for.
        let mut absent = std::process::Command::new("sleep")
            .arg("30")
            .spawn_locked()
            .unwrap();
        let refusal = launcher
            .adopt(surface("so.tilo.persons-app", absent.id()), pinned(&absent))
            .unwrap_err();
        assert!(refusal.contains("is no surface"), "{refusal}");
        // So is every app the image ships that declares no surface.
        for app in fleet_catalogue::default_apps().iter().filter(|app| **app != "so.tilo.window-menu") {
            let refusal = launcher.adopt(surface(app, absent.id()), pinned(&absent)).unwrap_err();
            assert!(refusal.contains("is no surface"), "{app}: {refusal}");
        }
        absent.kill().unwrap();
        absent.wait().unwrap();

        // The program the package signed is adopted as the surface it runs for.
        let mut matching = std::process::Command::new(installed.payload_root.join("probe"))
            .arg("30")
            .spawn_locked()
            .unwrap();
        let ticket = launcher
            .adopt(
                surface("so.tilo.window-menu", matching.id()),
                pinned(&matching),
            )
            .unwrap();
        assert_eq!(apps.tickets.kind(ticket), Some(executor::Kind::Session));

        // Another image under the app's name is refused, and the refusal names both sides. The
        // adopted surface keeps running meanwhile, so its own exit forgets no launch mid-count.
        let mut another = std::process::Command::new(installed.payload_root.join("other"))
            .arg("30")
            .spawn_locked()
            .unwrap();
        let before = apps.tickets.count();
        let refusal = launcher
            .adopt(
                surface("so.tilo.window-menu", another.id()),
                pinned(&another),
            )
            .unwrap_err();
        assert!(
            refusal.contains("probe") && refusal.contains("other"),
            "the program the package signed and the image that ran: {refusal}"
        );
        assert_eq!(apps.tickets.count(), before, "a refused adopt leaves no launch");
        another.kill().unwrap();
        another.wait().unwrap();
        // A surface this device holds no installed record of is refused, and no launch is left.
        let (_empty_temp, empty_root) = canonical_temp();
        let empty_store = Store::new(&empty_root);
        let empty_apps = Arc::new(
            super::apps(
                &empty_store,
                &empty_root,
                vec![empty_root.join("missing/tilo-launcher")],
            )
            .ordering_of_the_seat(),
        );
        let empty_launcher = DeviceLauncher(Arc::clone(&empty_apps));
        let before = empty_apps.tickets.count();
        let refusal = empty_launcher
            .adopt(
                surface("so.tilo.window-menu", matching.id()),
                pinned(&matching),
            )
            .unwrap_err();
        assert!(
            refusal.contains("no installed app whose program"),
            "an uninstalled surface: {refusal}"
        );
        assert_eq!(
            empty_apps.tickets.count(),
            before,
            "a refused adopt leaves no launch"
        );
        matching.kill().unwrap();
        matching.wait().unwrap();
    }
    // An open takes a launch the daemon decided before the open made its tab, so it waits for no
    // decision: the window is bound to the launch as its process is reported, only while the daemon
    // would still decide the launch, and never to a launch decided for another window.
    phase a_launch_decided_ahead_takes_its_window_only_while_it_may_start;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let apps = Arc::new(apps(&store, &root, vec![root.join("missing/tilo-launcher")]));
        let launcher = DeviceLauncher(Arc::clone(&apps));
        let decide = |window: Option<u64>| {
            let mut ask = LaunchAsk::package(VIEWER, WORKSPACE);
            ask.window = window;
            launcher.launch(ask).unwrap().ticket
        };
        let (ahead, kept, for_eight) = (decide(None), decide(None), decide(Some(8)));
        let mut child = std::process::Command::new("sleep").arg("30").spawn_locked().unwrap();
        launcher.started(ahead, child.id(), Some(7), pinned(&child)).unwrap();
        assert_eq!(
            launcher.admitted(ahead).map(|launch| launch.window),
            Some(Some(7)),
            "the launch is the window the open bound to it"
        );
        let another = launcher
            .started(for_eight, child.id(), Some(9), pinned(&child))
            .unwrap_err();
        assert!(another.contains("no window 9"), "{another}");
        // The app is removed while a decision of it is kept: the decision starts nothing now.
        std::fs::write(Layout::new(&store.root).registry(), "").unwrap();
        let removed = launcher
            .started(kept, child.id(), Some(10), pinned(&child))
            .unwrap_err();
        assert!(removed.contains("not installed"), "{removed}");
        assert_eq!(launcher.admitted(kept), None, "a refused launch is forgotten");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    // A shell whose link ended starts nothing more: the launches it was answered and never
    // started are forgotten, and one it started runs on.
    phase a_launch_an_ended_link_never_started_is_forgotten;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let apps = Arc::new(apps(&store, &root, vec![root.join("missing/tilo-launcher")]));
        let launcher = DeviceLauncher(Arc::clone(&apps));
        let decide = || launcher.launch(LaunchAsk::package(VIEWER, WORKSPACE)).unwrap().ticket;
        let (started, left) = (decide(), decide());
        let mut child = std::process::Command::new("sleep").arg("30").spawn_locked().unwrap();
        launcher.started(started, child.id(), Some(3), pinned(&child)).unwrap();
        launcher.link_ended(&[started, left]);
        assert!(launcher.admitted(started).is_some(), "a started launch runs on");
        let gone = launcher
            .started(left, child.id(), Some(4), pinned(&child))
            .unwrap_err();
        assert!(gone.contains("was ordered"), "{gone}");
        child.kill().unwrap();
        child.wait().unwrap();
    }
}

/// A workspace this device holds that refuses the publisher every app of [`Store::install`] is
/// signed by: the same grants as [`Granted`], and its revocation list as the held copy says.
struct Refusing;

impl LaunchGrantsSource for Refusing {
    fn launch_grants(&self, _workspace: &str) -> tilo_capabilities::LaunchGrants {
        tilo_capabilities::LaunchGrants {
            sandbox: Vec::new(),
        }
    }

    fn serves(&self, workspace: &str) -> bool {
        workspace == WORKSPACE
    }

    fn app_keeps_its_records(&self, workspace: &str, _: &str) -> bool {
        workspace == WORKSPACE
    }

    fn refused_publishers(&self, _: &str) -> Result<tilo_app_package::RevocationList, String> {
        Ok(tilo_app_package::RevocationList {
            revoked: vec![tilo_app_package::RevokedKey {
                pubkey_hex: hex_key(&SigningKey::from_bytes(&[7_u8; 32])),
                reason: "a probe".into(),
            }],
        })
    }
}

/// A workspace this device's person is a member of, whose copy has not arrived here yet: whom it
/// refuses is not known.
struct Arriving;

impl LaunchGrantsSource for Arriving {
    fn launch_grants(&self, _workspace: &str) -> tilo_capabilities::LaunchGrants {
        tilo_capabilities::LaunchGrants {
            sandbox: Vec::new(),
        }
    }

    fn serves(&self, workspace: &str) -> bool {
        workspace == WORKSPACE
    }

    fn app_keeps_its_records(&self, workspace: &str, _: &str) -> bool {
        workspace == WORKSPACE
    }

    fn refused_publishers(&self, _: &str) -> Result<tilo_app_package::RevocationList, String> {
        Err(crate::device::package_runs::not_loaded())
    }
}

// The daemon decides a launch against the publishers the workspace it holds refuses: a revoked
// publisher's app is refused before any process of it exists, whether the daemon starts it or
// orders it of the seat's shell, and no launcher is asked to judge it. While the workspace is
// still opening, a launch is refused in words a person reads, never judged by an empty list.
tilo_test_env::scenario! {
    fn a_launch_is_judged_by_the_workspace_this_device_holds;

    phase a_revoked_publishers_app_is_refused_before_it_starts;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let display = root.join("wayland-0");
        std::fs::write(&display, b"").unwrap();
        let mut environment = tilo_test_env::ScopedEnv::new();
        environment.set("WAYLAND_DISPLAY", &display);
        let started = root.join("started");
        let stand_in = tilo_test_env::stand_in(
            root.join("tilo-launcher"),
            &format!("touch {}\nsleep 30\n", started.display()),
        )
        .unwrap();
        for seat in [false, true] {
            let apps = installed(&store, &root, vec![stand_in.path().to_owned()]);
            granting(&apps, Arc::new(Refusing));
            apps.sign_launches_with(super::attested::test_signer());
            let apps = Arc::new(if seat { apps.ordering_of_the_seat() } else { apps });
            let decided = apps.launch_asked(&LaunchAsk::package(VIEWER, WORKSPACE));
            let pids: Vec<u32> = apps.launched.0.lock().unwrap().keys().copied().collect();
            for pid in &pids {
                let _ = std::process::Command::new("kill")
                    .arg(pid.to_string())
                    .status_locked();
            }
            let orders = apps.orders.waiting_now();
            assert!(
                decided.as_ref().is_err_and(|error| error.contains("revoked")),
                "the daemon decided a launch of a revoked publisher's app (seat: {seat}): \
                 {decided:?}, orders {orders:?}, processes {pids:?}"
            );
            assert_eq!(orders, 0, "a refused launch is ordered of no one");
            assert!(pids.is_empty(), "a refused launch starts no process");
        }
        assert!(!started.exists(), "no launcher was asked to judge it");
    }

    phase a_trusted_publishers_app_is_ordered;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let apps = Arc::new(
            apps(&store, &root, vec![root.join("missing/tilo-launcher")]).ordering_of_the_seat(),
        );
        let decided = apps.launch_asked(&LaunchAsk::package(VIEWER, WORKSPACE));
        assert!(decided.is_ok(), "a trusted publisher's app launches: {decided:?}");
        assert_eq!(apps.orders.waiting_now(), 1, "its launch is ordered of the seat");
    }

    phase a_revoked_publishers_record_reader_and_connection_start_nothing;
    {
        use tilo_workspace_search::records::{RecordReader as _, Unread};
        const BRIDGE: &str = "so.tilo.bridge";
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(
            BRIDGE,
            &manifest(BRIDGE, "gui", "connection = true\n"),
            &[("probe", b"binary")],
        );
        let started = root.join("started");
        let stand_in = tilo_test_env::stand_in(
            root.join("tilo-launcher"),
            &format!("touch {}\n", started.display()),
        )
        .unwrap();
        let apps = installed(&store, &root, vec![stand_in.path().to_owned()]);
        granting(&apps, Arc::new(Refusing));
        apps.sign_launches_with(super::attested::test_signer());
        let read = apps.entries(WORKSPACE, BRIDGE, b"{}");
        assert!(
            matches!(&read, Err(Unread::Refused(why)) if why.contains("revoked")),
            "search reads no record through a revoked publisher's program: {read:?}"
        );
        let connected = connection_started(&apps, WORKSPACE, BRIDGE);
        assert!(
            connected
                .as_ref()
                .is_err_and(|refusal| refusal.reason.contains("revoked")),
            "a revoked publisher's connection is refused: {connected:?}"
        );
        assert!(!started.exists(), "no launcher was started for it");
    }

    phase a_members_workspace_whose_copy_has_not_arrived_launches_nothing;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let started = root.join("started");
        let stand_in = tilo_test_env::stand_in(
            root.join("tilo-launcher"),
            &format!("touch {}\n", started.display()),
        )
        .unwrap();
        for seat in [false, true] {
            let apps = installed(&store, &root, vec![stand_in.path().to_owned()]);
            granting(&apps, Arc::new(Arriving));
            apps.sign_launches_with(super::attested::test_signer());
            let apps = if seat { apps.ordering_of_the_seat() } else { apps };
            let refused = apps
                .launch_asked(&LaunchAsk::package(VIEWER, WORKSPACE))
                .unwrap_err();
            assert!(
                refused.contains("hasn't loaded your workspace yet"),
                "a launch is refused in words until the copy arrives (seat: {seat}): {refused}"
            );
            assert_eq!(apps.orders.waiting_now(), 0, "nothing is ordered");
        }
        assert!(!started.exists(), "no launcher was started");
    }

    phase a_launch_while_the_workspace_opens_is_refused_in_words;
    {
        let (_temp, root) = canonical_temp();
        let mut store = Store::new(&root);
        store.install(VIEWER, &manifest(VIEWER, "gui", ""), &[("probe", b"binary")]);
        let apps = Arc::new(installed(
            &store,
            &root,
            vec![root.join("missing/tilo-launcher")],
        ));
        let refused = apps
            .launch_asked(&LaunchAsk::package(VIEWER, WORKSPACE))
            .unwrap_err();
        assert!(
            refused.contains("hasn't loaded your workspace yet"),
            "a launch before the workspace's copy is loaded is refused in a person's words: \
             {refused}"
        );
    }
}
