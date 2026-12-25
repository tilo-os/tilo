use super::*;
use tilo_app_launch::output::OutputTail;
use tilo_app_launch::{End, Event};
use tilo_desktop_policy::Window;

const WORKSPACE: &str = "6f1c2a3b-4d5e-4f60-8a7b-9c0d1e2f3a4b";

fn apps() -> Apps {
    Apps::with_launcher(SessionEnvironment::default(), None, None)
}

/// A package opening a file of the person's is handed its choice's reference: the app opens it
/// through the descriptor the chooser gave, never by the device's own path. Only the app that
/// opened it reaches the choice, and reopening a reference it already holds opens it again.
#[test]
fn a_package_opening_a_file_reads_its_bytes_where_its_sandbox_holds_it() {
    use std::io::Read as _;
    let home = tempfile::tempdir().unwrap();
    let agenda = home.path().join("Agenda.docx");
    std::fs::write(&agenda, b"PK agenda").unwrap();
    let workspace = Workspace::new(WORKSPACE, home.path().join("capabilities"));
    let chosen = std::sync::Arc::new(tilo_dialogs::chosen::ChosenTable::new());
    let launch = Launch::Package {
        app: "so.tilo.word-processor".to_owned(),
        open: Some(tilo_app_launch::Open::File(agenda.clone())),
    };

    let given = handed(&launch, &workspace, Some(&chosen)).unwrap();
    let Launch::Package {
        open: Some(tilo_app_launch::Open::File(opened)),
        ..
    } = given.as_ref()
    else {
        panic!("the launch still opens a file: {given:?}");
    };
    assert!(
        opened.starts_with(tilo_dialogs::chosen::CHOSEN_ROOT),
        "{}",
        opened.display()
    );
    assert_eq!(opened.file_name(), agenda.file_name(), "named as it is");
    let key = tilo_dialogs::chosen::AppKey::new(WORKSPACE, "so.tilo.word-processor").unwrap();
    let held = chosen.looked_up(&key, opened).expect("the app's choice");
    let mut bytes = Vec::new();
    std::fs::File::open(&held.host)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(bytes, b"PK agenda");
    let other = tilo_dialogs::chosen::AppKey::new(WORKSPACE, "so.tilo.notes").unwrap();
    assert!(
        chosen.looked_up(&other, opened).is_none(),
        "handed to the app that opens it alone"
    );

    assert_eq!(
        handed(&given, &workspace, Some(&chosen)).unwrap().as_ref(),
        given.as_ref(),
        "reopening the app's own document, as its history names it, opens it again"
    );
    assert!(
        handed(&launch, &workspace, None).is_err(),
        "no app is started on a path its sandbox cannot read"
    );
    let folder = Launch::Package {
        app: "so.tilo.file-explorer".to_owned(),
        open: Some(tilo_app_launch::Open::File(home.path().to_path_buf())),
    };
    assert_eq!(handed(&folder, &workspace, None).unwrap().as_ref(), &folder);
}

/// A launch takes the compositor's render node once the compositor has one, though the session
/// asked before its backend named it; the node it took then stays.
#[test]
fn a_launch_follows_the_render_node_the_compositor_names_later() {
    let apps = apps();
    apps.set_render_node(None);
    apps.follow_render_node(|| None, false);
    assert_eq!(apps.state.borrow().render_node, None);
    assert!(
        !apps.state.borrow().software,
        "nothing is decided before the first frame"
    );
    apps.follow_render_node(|| Some(PathBuf::from("/dev/dri/card1")), true);
    assert_eq!(
        apps.state.borrow().render_node.as_deref(),
        Some(Path::new("/dev/dri/card1"))
    );
    apps.follow_render_node(|| Some(PathBuf::from("/dev/dri/renderD128")), true);
    assert_eq!(
        apps.state.borrow().render_node.as_deref(),
        Some(Path::new("/dev/dri/card1")),
        "the node it took stays"
    );
}

/// A compositor that has drawn with no GPU to import from draws in software, and the apps it
/// opens are handed the software renderer's pin, where this machine has one.
#[cfg(target_os = "linux")]
#[test]
fn a_compositor_that_drew_without_a_gpu_pins_its_apps_to_the_software_renderer() {
    let apps = apps();
    apps.follow_render_node(|| None, true);
    let state = apps.state.borrow();
    assert!(state.software);
    assert_eq!(state.render_node, None);
    match launcher::gpu::software_pin(&launcher::gpu::IcdSearch::default()) {
        Ok(pin) => {
            for (key, value) in pin.env() {
                assert_eq!(
                    state.environment.variables().get(key),
                    Some(&value),
                    "{key}"
                );
            }
        }
        Err(_) => assert!(
            !state.environment.forwarded.contains_key("VK_DRIVER_FILES"),
            "no software renderer here, so nothing is pinned"
        ),
    }
}

/// The desktop the apps are started from, as wide as an output: where their tabs and the
/// answers in them stand.
fn shell() -> ShellDesktop {
    let desktop = crate::platform::surfaces::desktop(tilo_desktop_model::WorkspaceId::new(), 7);
    desktop.with_policy(|policy| policy.set_viewport_width(1200.0));
    desktop
}

/// The room is absent on this device. Exercise the real shell queue and the session pass
/// while the wait is still in force, so even an attempted start cannot run a program.
#[cfg(target_os = "linux")]
#[test]
fn a_host_launch_closed_before_its_workspace_arrives_leaves_the_queue() {
    use tilo_session_core::desktop::navigation::{ChromeEffect, LayoutEffect};

    let _home = tilo_test_env::TestHome::new().unwrap();
    let apps = apps();
    let desktop = shell();
    apps.attach(desktop.clone());
    let workspace = desktop.with_policy(|policy| policy.handle().read(|tree| tree.active));
    apps.follow_awaited_workspace(Some(workspace));
    let open = || {
        let launch = Launch::Host {
            desktop_id: "org.example.Kept".into(),
            open: None,
        };
        desktop
            .with_policy(|policy| {
                policy.handle().dispatch(ChromeEffect::OpenApp {
                    app: launch.id(),
                    beside: None,
                    background: None,
                    float: None,
                })
            })
            .unwrap();
        desktop.pass();
        apps.start_asked();
        let state = apps.state.borrow();
        assert_eq!(state.deferred.len(), 1);
        state.deferred[0].asked.tab.expect("the shell holds a tab")
    };
    let close = |tab: u64| {
        desktop
            .with_policy(|policy| {
                policy.handle().dispatch(LayoutEffect::CloseTab {
                    tab: tab.to_string(),
                })
            })
            .unwrap();
        desktop.pass();
        apps.start_asked();
        assert!(apps.state.borrow().deferred.is_empty());
    };
    let cancelled = open();
    close(cancelled);
    let next = open();
    assert_ne!(next, cancelled);
    close(next);
    apps.follow_awaited_workspace(None);
    apps.start_asked();
    assert!(apps.state.borrow().launched.is_empty());
    assert!(apps.state.borrow().deciding.is_empty());
}

/// The second ask is ready first. Refuse it at the session's normal admission boundary
/// to observe the destination without starting anything, then cancel the first tab.
#[cfg(target_os = "linux")]
#[test]
fn a_host_launch_owns_its_plan_while_another_workspace_starts_the_same_app() {
    use tilo_session_core::desktop::navigation::LayoutEffect;

    let _home = tilo_test_env::TestHome::new().unwrap();
    let apps = apps();
    let desktop = shell();
    apps.attach(desktop.clone());
    let waiting = desktop.with_policy(|policy| policy.handle().read(|tree| tree.active));
    let ready = apps.workspace_named(WORKSPACE);
    let attempts = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&attempts);
    apps.lend_admission(Rc::new(move |workspace| {
        seen.borrow_mut().push(workspace.to_owned());
        Some("Unavailable in this workspace".into())
    }));
    let launch = Launch::Host {
        desktop_id: "org.example.Kept".into(),
        open: None,
    };
    let open = |workspace: &Workspace, item: &str| {
        assert!(
            apps.ask_shell(&launch, workspace, false, Some(item), None)
                .unwrap()
        );
        desktop.pass();
        apps.start_asked();
    };
    apps.follow_awaited_workspace(Some(waiting));
    open(&apps.active_workspace(), "first");
    let tab = apps.state.borrow().deferred[0].asked.tab.unwrap();
    open(&ready, "second");
    assert_eq!(*attempts.borrow(), [WORKSPACE]);
    {
        let state = apps.state.borrow();
        let [pending] = state.deferred.as_slice() else {
            panic!("only the first tab waits");
        };
        assert_eq!(pending.asked.tab, Some(tab));
        assert_eq!(
            pending.plan.as_ref().unwrap().reveal.as_deref(),
            Some("first")
        );
    }
    desktop
        .with_policy(|policy| {
            policy.handle().dispatch(LayoutEffect::CloseTab {
                tab: tab.to_string(),
            })
        })
        .unwrap();
    desktop.pass();
    apps.follow_awaited_workspace(None);
    apps.start_asked();
    assert!(apps.state.borrow().deferred.is_empty());
    assert_eq!(
        *attempts.borrow(),
        [WORKSPACE],
        "nothing inherited the cancelled start"
    );
    open(&apps.active_workspace(), "third");
    assert_eq!(*attempts.borrow(), [WORKSPACE, &waiting.to_string()]);
}

/// Record that this session started launch `id` of `app` as process `pid`, `lived` ago, and
/// how far it got: what [`Apps::spawn`] writes when it starts an app, without a process here.
fn note_launch(
    apps: &Apps,
    id: u64,
    app: &str,
    pid: Option<u32>,
    instance: Option<u64>,
    lived: std::time::Duration,
    got: Got,
) {
    let started = std::time::Instant::now()
        .checked_sub(lived)
        .expect("the clock reads past the launch");
    apps.state.borrow_mut().launched.insert(
        id,
        Launching {
            asked: app.to_owned(),
            app: app.to_owned(),
            workspace: WORKSPACE.to_owned(),
            pid,
            instance,
            window: None,
            tab: None,
            started,
            got,
        },
    );
}

/// What the desktop shows after `end` ended the app `asked` , which this session started with
/// a window that came; `asked_to_end` when the person's own Quit ended it.
fn showed_after(end: End, asked_to_end: bool) -> Vec<String> {
    showed_after_in(end, asked_to_end, || false)
}

/// [`showed_after`] in a session that `session_ending` says was told to end, or not.
fn showed_after_in(end: End, asked_to_end: bool, session_ending: fn() -> bool) -> Vec<String> {
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    apps.state.borrow_mut().session_ending = session_ending;
    let desktop = shell();
    apps.attach(desktop.clone());
    note_launch(
        &apps,
        1,
        "example.Canvas",
        None,
        None,
        std::time::Duration::ZERO,
        Got::Landed,
    );
    apps.state.borrow().spawner.report(Event {
        id: 1,
        app: "example.Canvas".to_owned(),
        title: "Canvas".to_owned(),
        end,
        killed: false,
        asked_to_end,
        said: OutputTail::default(),
    });
    apps.follow();
    texts(&desktop)
}

/// An app that ends cleanly before the window the person asked for came never opened: its tab
/// says it could not open, as for an app that crashed, instead of waiting on a window that is
/// not coming. Chat did that on the e2e-ws-branch box and left nothing anywhere.
#[test]
fn an_app_that_ends_cleanly_before_its_window_came_could_not_open() {
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    let desktop = shell();
    apps.attach(desktop.clone());
    desktop
        .with_policy(|policy| {
            policy.handle().dispatch(
                tilo_session_core::desktop::navigation::ChromeEffect::OpenApp {
                    app: "example.Canvas".into(),
                    beside: None,
                    background: None,
                    float: None,
                },
            )
        })
        .unwrap();
    desktop.pass();
    let asked = desktop.take_launches();
    assert_eq!(asked.len(), 1, "the person asked for Canvas");
    // The launch was asked for the tab the shell held for it, and ended before its window
    // came.
    note_launch(
        &apps,
        1,
        "example.Canvas",
        None,
        asked[0].tab,
        std::time::Duration::ZERO,
        Got::Arriving,
    );
    apps.state.borrow().spawner.report(Event {
        id: 1,
        app: "example.Canvas".to_owned(),
        title: "Canvas".to_owned(),
        end: End::exited(0),
        killed: false,
        asked_to_end: false,
        said: OutputTail::default(),
    });
    apps.follow_ended();
    let shown = texts(&desktop);
    assert!(
        shown.iter().any(|text| text.contains("could not open")),
        "the tab says Canvas could not open: {shown:?}"
    );
}

/// What a person reads when a launch starts nothing: an app this device does not have says so
/// under the card's title, and no refusal shows a package id.
#[test]
fn a_refusal_names_the_app_as_the_shell_names_it() {
    let activity = tilo_app_launch::PlanError::NotInstalled("so.tilo.activity".into());
    assert_eq!(
        refusal_said(&activity),
        "It is not installed on this machine"
    );
    let content = tilo_app_launch::PlanError::ContentUnavailable {
        app: "so.tilo.activity".into(),
    };
    assert!(
        !refusal_said(&content).contains("so.tilo."),
        "no package id: {}",
        refusal_said(&content)
    );
}

/// An app opened with no tab waiting for it (through the applications action, as an agent or
/// a test opens one) that ends at once without ever showing a window never opened: the person
/// is told it could not open, with what the app itself said, whether it exited 0 or not.
/// Chat did that on the e2e-ws-branch box, nineteen times, and left nothing anywhere.
/// `apps` started the app `example.Canvas` as process `id`, `lived` ago, and it ended as `end`
/// saying `said` on stderr.
fn canvas_ended(apps: &Apps, id: u64, lived: std::time::Duration, end: End, said: &[&str]) {
    note_launch(apps, id, "example.Canvas", None, None, lived, Got::Arriving);
    apps.state.borrow().spawner.report(Event {
        id,
        app: "example.Canvas".to_owned(),
        title: "Canvas".to_owned(),
        end,
        killed: false,
        asked_to_end: false,
        said: OutputTail {
            stderr: said.iter().map(|line| (*line).to_owned()).collect(),
            stdout: Vec::new(),
            dropped: 0,
        },
    });
}

/// What the desktop says now, after its pass: each tab's title, and what a tab says in place of
/// a window that did not come or went away, with its button.
fn texts(desktop: &ShellDesktop) -> Vec<String> {
    desktop.pass();
    desktop.with_policy(|policy| {
        let mut shown: Vec<String> = policy.handle().read(|tree| {
            tree.workspaces
                .iter()
                .flat_map(|workspace| &workspace.strips)
                .flat_map(|strip| &strip.window_groups)
                .flat_map(|group| &group.tabs)
                .map(|tab| tab.title.clone())
                .collect()
        });
        for (_, said) in policy.said_in_tabs() {
            shown.extend(
                [said.what, said.why]
                    .into_iter()
                    .filter(|text| !text.is_empty()),
            );
            shown.extend(said.retry);
        }
        shown
    })
}

/// What the answers on the desktop keep behind their Details: what the launch said.
fn details(desktop: &ShellDesktop) -> Vec<String> {
    desktop.pass();
    desktop.with_policy(|policy| {
        policy
            .said_in_tabs()
            .into_iter()
            .map(|(_, said)| said.technical_details)
            .collect()
    })
}

/// What the cards on the desktop say of why the app did not come, as the shell draws them: the
/// shell's own sentence, and what the app itself said, which the card quotes under it.
fn described(desktop: &ShellDesktop) -> Vec<String> {
    desktop.pass();
    desktop.with_policy(|policy| {
        policy
            .said_in_tabs()
            .into_iter()
            .flat_map(|(_, said)| [said.why, said.said])
            .filter(|text| !text.is_empty())
            .collect()
    })
}

/// An app that ended without ever showing a window never opened, however long it ran first
/// (Chat joined its workspace's record and went, on the e2e-ws-branch box) and however it
/// ended: the person is told it could not open, with what it said, though no tab waited.
#[test]
fn an_app_that_ends_without_ever_showing_a_window_could_not_open() {
    for (n, end) in [End::exited(0), End::exited(1)].into_iter().enumerate() {
        let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
        let desktop = shell();
        apps.attach(desktop.clone());
        let id = u64::try_from(n).unwrap() + 1;
        let lived = std::time::Duration::from_secs(30);
        canvas_ended(&apps, id, lived, end, &["the display refused this app"]);
        apps.follow_ended();
        let shown = texts(&desktop);
        assert!(
            shown.iter().any(|text| text.contains("could not open")),
            "{n}: the person is told Canvas could not open: {shown:?}"
        );

        let said = described(&desktop);
        assert!(
            said.iter()
                .any(|word| word.contains("It stopped before its window appeared.")),
            "{n}: the card says in the shell's words why the window did not come: {said:?}"
        );
        assert!(
            said.iter()
                .any(|word| *word == "the display refused this app"),
            "{n}: with what Canvas said, quoted under it: {said:?}"
        );
        // What the app printed waits behind the card's Details, kept in the app's own words for
        // whoever opens them.
        let detailed = details(&desktop);
        assert!(
            detailed
                .iter()
                .any(|details| details.contains("the display refused this app")),
            "{n}: with what Canvas said: {detailed:?}"
        );
    }
}

/// A launch that failed says the app's own last word, not the launcher's account of how it ended:
/// "tilo-launcher: … ended: exit status: 1" is nothing a person can act on, so it is no reason the
/// card gives.
#[test]
fn a_launchers_account_of_a_failed_launch_is_not_its_reason() {
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    let desktop = shell();
    apps.attach(desktop.clone());
    canvas_ended(
        &apps,
        1,
        std::time::Duration::from_secs(1),
        End::exited(1),
        &[
            "the display refused this app",
            "tilo-launcher: so.tilo.canvas ended: exit status: 1",
        ],
    );
    apps.follow_ended();
    let shown = texts(&desktop);
    let said = described(&desktop);
    assert!(
        said.iter()
            .any(|word| word.contains("It stopped before its window appeared.")),
        "the card leads with the shell's words: {said:?}"
    );
    assert!(
        said.iter()
            .any(|word| *word == "the display refused this app"),
        "with the app's own reason quoted under it: {said:?}"
    );
    assert!(
        !shown.iter().any(|text| text.contains("tilo-launcher:")),
        "the launcher's account is never what the card says: {shown:?}"
    );
}

/// A program that printed several lines as it failed is quoted by all of its last lines: a launch
/// that died inside its sandbox says what it was doing as it went, not one arbitrary line of it.
#[test]
fn a_launch_quotes_every_last_line_its_program_printed() {
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    let desktop = shell();
    apps.attach(desktop.clone());
    canvas_ended(
        &apps,
        1,
        std::time::Duration::from_secs(1),
        End::exited(2),
        &[
            "tilolang: the module was not read",
            "tilo-sandbox-exec: landlock: fully enforced (42 ro, 6 rw)",
            "tilo-launcher: so.tilo.canvas ended: exit status: 2",
        ],
    );
    apps.follow_ended();
    let said = described(&desktop);
    assert!(
        said.iter().any(|word| {
            *word
                == "tilolang: the module was not read\n\
                      tilo-sandbox-exec: landlock: fully enforced (42 ro, 6 rw)"
        }),
        "both of the app's lines are quoted under the card's sentence: {said:?}"
    );
}

/// A program that printed nothing of its own is still answered by how it ended: the card and the
/// reason an agent reads name the end, without the launcher's prefix, rather than only a sentence.
#[test]
fn a_silent_launch_says_how_it_ended() {
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    let desktop = shell();
    apps.attach(desktop.clone());
    canvas_ended(
        &apps,
        1,
        std::time::Duration::from_secs(1),
        End::exited(2),
        &[
            "tilo-launcher: so.tilo.canvas ran bwrap --unshare-all --clearenv",
            "tilo-launcher: so.tilo.canvas ended: exit status: 2",
        ],
    );
    apps.follow_ended();
    let shown = texts(&desktop);
    let said = described(&desktop);
    assert!(
        said.iter().any(|word| {
            *word
                == "so.tilo.canvas ran bwrap --unshare-all --clearenv\n\
                      so.tilo.canvas ended: exit status: 2"
        }),
        "the card says how the launch ended when the program said nothing: {said:?}"
    );
    assert!(
        !shown.iter().any(|text| text.contains("tilo-launcher:")),
        "the launcher's prefix is dropped from what the card says: {shown:?}"
    );
}

/// An app that showed a window and later ended cleanly opened: its end is no notice, even once
/// its window is gone from the shell.
#[test]
fn an_app_that_showed_a_window_and_ended_is_no_notice() {
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    let desktop = shell();
    apps.attach(desktop.clone());
    let lived = std::time::Duration::from_secs(30);
    // A process no longer running stands for the launch's: only its descent matters here.
    let pid = 4_242;
    note_launch(
        &apps,
        1,
        "example.Canvas",
        Some(pid),
        None,
        lived,
        Got::Arriving,
    );
    let window = Window {
        id: 11,
        app_id: Some("example.Canvas".into()),
        title: Some("Canvas".into()),
        pid: Some(pid),
        ..Window::default()
    };
    desktop
        .with_policy(|policy| policy.map(window))
        .expect("the window maps");
    texts(&desktop);
    // The session's pass reads the window the desktop placed as this launch's own.
    apps.follow_ended();
    assert_eq!(
        apps.launch_state("example.Canvas", WORKSPACE),
        Some(LaunchState::Landed),
        "a window of the launch's own process appeared"
    );
    desktop.with_policy(|policy| policy.unmap(11));
    texts(&desktop);
    apps.state.borrow().spawner.report(Event {
        id: 1,
        app: "example.Canvas".to_owned(),
        title: "Canvas".to_owned(),
        end: End::exited(0),
        killed: false,
        asked_to_end: false,
        said: OutputTail::default(),
    });
    apps.follow_ended();
    let shown = texts(&desktop);
    assert!(
        !shown.iter().any(|text| text.contains("could not open")),
        "Canvas opened, and closing is no notice: {shown:?}"
    );
}

#[test]
fn an_app_closed_for_memory_says_so_instead_of_crashing() {
    let closed = showed_after(End::signalled(9).remembering(Cause::Kernel), false);
    assert!(
        closed
            .iter()
            .any(|text| text.contains("was closed to free memory")),
        "the notice says the session ended it: {closed:?}"
    );
    assert!(
        !closed.iter().any(|text| text.contains("stopped working")),
        "a closing the session did is not a crash: {closed:?}"
    );
    assert!(
        closed.iter().any(|text| text == "Reopen"),
        "the notice offers a way back: {closed:?}"
    );

    let runaway = showed_after(End::signalled(9).remembering(Cause::Runaway), false);
    assert!(
        runaway
            .iter()
            .any(|text| text.contains("was using too much memory")),
        "a runaway app is told apart: {runaway:?}"
    );

    let crashed = showed_after(End::signalled(9), false);
    assert!(
        crashed
            .iter()
            .any(|text| text.starts_with("Canvas stopped working")),
        "without a cause the same end is still a crash: {crashed:?}"
    );
}

/// A stop the person asked for — Quit in the app's own place — is theirs, as closing the app's
/// last window is: the tab closes quietly, and nothing says it stopped working.
#[test]
fn a_stop_the_person_asked_for_is_not_a_crash() {
    let quit = showed_after(End::signalled(libc::SIGTERM), true);
    assert!(
        !quit.iter().any(|text| text.contains("stopped working")),
        "the person's own Quit is no crash: {quit:?}"
    );
    assert!(
        !quit.iter().any(|text| text == "Reopen"),
        "and nothing offers to reopen what the person just closed: {quit:?}"
    );
    let crashed = showed_after(End::signalled(libc::SIGTERM), false);
    assert!(
        crashed
            .iter()
            .any(|text| text.starts_with("Canvas stopped working")),
        "the same end the session did not ask for is still a crash: {crashed:?}"
    );
}

/// A logout or a shutdown stops the session's whole process group at once: an app it ends in
/// that stroke did not stop working, so its tab is left as the person had it for the next login
/// to open again, and offers no reopen.
#[test]
fn an_app_ended_by_the_session_ending_is_not_a_crash() {
    let ended = showed_after_in(End::signalled(libc::SIGTERM), false, || true);
    assert!(
        !ended.iter().any(|text| text.contains("stopped working")),
        "an app the session's own stop ended is no crash: {ended:?}"
    );
    assert!(
        !ended.iter().any(|text| text == "Reopen"),
        "and its tab offers no reopen: {ended:?}"
    );
}

/// A Windows program is asked by its entry in the manager's list, which is no name a person
/// reads: the tab that answers for it names it as the manager does. One that never showed a
/// window leaves no tab at all — the manager that started it says what became of it.
#[test]
fn a_windows_program_is_named_by_its_name_and_a_windowless_one_leaves_no_tab() {
    const ENTRY: &str = "windows-1c8152bfbdd80870708389a79cf20728";
    let started = |apps: &Apps, instance: Option<u64>| {
        apps.state.borrow_mut().launched.insert(
            1,
            Launching {
                asked: format!("{}{ENTRY}", crate::windows_compat::ASKED_PREFIX),
                app: "app-1c8152bfbdd80870708389a79cf20728".to_owned(),
                workspace: WORKSPACE.to_owned(),
                pid: None,
                instance,
                window: None,
                tab: None,
                started: std::time::Instant::now(),
                got: Got::Arriving,
            },
        );
    };
    let ended = |apps: &Apps| {
        apps.state.borrow().spawner.report(Event {
            id: 1,
            app: "app-1c8152bfbdd80870708389a79cf20728".to_owned(),
            title: "Plink".to_owned(),
            end: End::exited(1),
            killed: false,
            asked_to_end: false,
            said: OutputTail::default(),
        });
        apps.follow_ended();
    };

    // A program that never showed a window: no tab, and nothing that names an entry.
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    let desktop = shell();
    apps.attach(desktop.clone());
    started(&apps, None);
    ended(&apps);
    let shown = texts(&desktop);
    assert!(
        !shown.iter().any(|text| text.contains("could not open")),
        "a Windows program that never showed leaves no tab: {shown:?}"
    );

    // A tab the shell held for it says it did not open, naming the program as its manager does.
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    let desktop = shell();
    apps.attach(desktop.clone());
    desktop
        .with_policy(|policy| {
            policy.handle().dispatch(
                tilo_session_core::desktop::navigation::ChromeEffect::OpenApp {
                    app: "example.Canvas".into(),
                    beside: None,
                    background: None,
                    float: None,
                },
            )
        })
        .unwrap();
    desktop.pass();
    let asked = desktop.take_launches();
    assert_eq!(asked.len(), 1, "a tab is held");
    started(&apps, asked[0].tab);
    ended(&apps);
    let shown = texts(&desktop);
    assert!(
        shown
            .iter()
            .any(|text| text.contains("Plink") && text.contains("could not open")),
        "the tab names Plink, as its manager does: {shown:?}"
    );
    assert!(
        !shown.iter().any(|text| text.contains(ENTRY)),
        "and never the entry it is asked by: {shown:?}"
    );
}

/// A program the person quits before its window came leaves no tab behind: the tab the shell
/// held for that window closes, rather than waiting forever or answering a quit it did not cause.
#[test]
fn a_stop_the_person_asked_for_before_the_window_came_closes_its_tab() {
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    let desktop = shell();
    apps.attach(desktop.clone());
    desktop
        .with_policy(|policy| {
            policy.handle().dispatch(
                tilo_session_core::desktop::navigation::ChromeEffect::OpenApp {
                    app: "example.Canvas".into(),
                    beside: None,
                    background: None,
                    float: None,
                },
            )
        })
        .unwrap();
    desktop.pass();
    let asked = desktop.take_launches();
    assert_eq!(asked.len(), 1, "the person asked for Canvas");
    note_launch(
        &apps,
        1,
        "example.Canvas",
        None,
        asked[0].tab,
        std::time::Duration::ZERO,
        Got::Arriving,
    );
    apps.state.borrow().spawner.report(Event {
        id: 1,
        app: "example.Canvas".to_owned(),
        title: "Canvas".to_owned(),
        end: End::signalled(libc::SIGTERM),
        killed: false,
        asked_to_end: true,
        said: OutputTail::default(),
    });
    apps.follow_ended();
    let shown = texts(&desktop);
    assert!(
        !shown.iter().any(|text| text.contains("could not open")),
        "the person's Quit did not fail to open anything: {shown:?}"
    );
    assert!(
        !shown.iter().any(|text| text.contains("stopped working")),
        "and it is no crash: {shown:?}"
    );
    let tab = asked[0].tab.expect("a tab was held");
    assert!(
        !desktop.with_policy(|policy| policy.handle().read(|tree| tree.tab(tab).is_some())),
        "the tab held for the window is closed: {shown:?}"
    );
}

/// A launch a service asked for and the device's daemon refused leaves no tab behind: the tab the
/// shell held for its window goes as the refusal reaches the service that asked, instead of
/// standing in the strip as a placeholder the desktop saves and restores.
#[test]
fn a_refused_launch_a_service_asked_for_leaves_no_tab() {
    let apps = Apps::with_launcher(SessionEnvironment::from_process(), None, None);
    let desktop = shell();
    apps.attach(desktop.clone());
    desktop
        .with_policy(|policy| {
            policy.handle().dispatch(
                tilo_session_core::desktop::navigation::ChromeEffect::OpenApp {
                    app: "example.Canvas".into(),
                    beside: None,
                    background: None,
                    float: None,
                },
            )
        })
        .unwrap();
    desktop.pass();
    let asked = desktop.take_launches();
    let tab = asked[0].tab.expect("the shell holds a tab for the launch");

    // A service asks for the launch, and the daemon refuses it.
    let launches = std::sync::Arc::new(crate::Launches::default());
    let (handed, over) = std::sync::mpsc::channel();
    launches.waking(std::sync::Arc::new(move || {
        let _ = handed.send(());
    }));
    let asking = {
        let launches = std::sync::Arc::clone(&launches);
        std::thread::spawn(move || {
            launches.launch_in("example.Canvas", WORKSPACE, None, &LaunchPlace::Focus)
        })
    };
    over.recv_timeout(ASKED_FOR)
        .expect("the service's launch reaches the session");
    let request = launches
        .take_waiting()
        .pop()
        .expect("the service's launch waits for the session");
    // A real daemon with no package launcher refuses the request on its
    // shell link. The answer has to travel back through that same link.
    let daemon = crate::daemon_fixture::TestDaemon::start();
    launches.link(daemon.shell_client());
    let crate::launches::Decision::Deciding(id) = launches
        .order(runtime_collab::wire::shell::LaunchAsk::package(
            "example.Canvas",
            WORKSPACE,
        ))
        .expect("the launch was put to the daemon")
    else {
        panic!("the app had no advance decision");
    };
    apps.state.borrow_mut().deciding.insert(
        id,
        Deciding {
            again: Box::new(|_| Ok(true)),
            app: "example.Canvas".to_owned(),
            tab: Some(tab),
            asker: Some(request),
        },
    );
    over.recv_timeout(ASKED_FOR)
        .expect("the daemon's answer reaches the session");
    apps.start_decided(&launches);

    assert!(
        asking.join().expect("the asking thread ends").is_err(),
        "the service that asked hears the refusal"
    );
    assert!(
        !desktop.with_policy(|policy| policy.handle().read(|tree| tree.tab(tab).is_some())),
        "the tab the shell held for the refused launch is gone"
    );
}

/// How long a test waits for the session's own threads before it is a fault.
const ASKED_FOR: std::time::Duration = std::time::Duration::from_secs(30);

/// A VM launch must carry the visitor flag through the daemon's decision and the window's
/// hand-off. The VM record stays with the placement, never a document the app is asked to join.
#[cfg(target_os = "linux")]
#[test]
fn a_placed_visitors_window_opens_on_the_app_itself() {
    use tilo_workspace_service::environment::{VM_APP, VM_RECORD};

    let launch = |app: &str, record: &str, visitor| Launch::Record {
        app: app.to_owned(),
        record: record.to_owned(),
        visitor,
    };
    let workspace = Workspace::new(WORKSPACE, std::path::PathBuf::new());
    let placed = launch(VM_APP, VM_RECORD, true);
    let ask = asked_of(&placed, &workspace, false, Some(42)).expect("the daemon gets a launch");
    assert_eq!(ask.workspace, WORKSPACE);
    assert_eq!(ask.window, Some(42));
    assert_eq!(ask.app, VM_APP);
    assert!(ask.visitor);
    assert_eq!(ask.open, None);
    let opens = window_opens(&placed, None, true).expect("the hosted page opens");
    assert!(opens.visitor);
    assert_eq!(opens.record, None);
    assert_eq!(opens.link, None);

    for invalid in [
        launch(VM_APP, VM_RECORD, false),
        launch("so.tilo.notes", VM_RECORD, true),
        launch(VM_APP, "another-placement", true),
    ] {
        assert!(asked_of(&invalid, &workspace, false, Some(42)).is_none());
    }
}

/// A hosted window's instance is handed the file its launch opened as the content it is: the same
/// `File` a chooser gives the app, its hash and its name, never a path its process has nowhere to
/// read.
#[test]
fn a_hosted_window_opens_a_file_by_its_content_and_name() {
    let hash = "ab".repeat(32);
    let launch =
        Launch::parse(&format!("content:so.tilo.notes:{hash}:plan.md")).expect("a content launch");
    let opens = window_opens(&launch, None, true).expect("a hosted window opens a file");
    assert_eq!(
        opens.content,
        Some(tilo_app_launch::ContentOpen {
            hash,
            name: Some("plan.md".into()),
        })
    );
    assert_eq!(
        opens.open, None,
        "an app with no path of its own is handed none"
    );
    // A window that holds its app's data opens the path itself, and no content.
    assert_eq!(
        window_opens(&launch, None, false)
            .expect("a window of an app that holds its data")
            .content,
        None
    );
    // A path is no file for a hosted window: nothing in its process could read it.
    let path = Launch::Package {
        app: "so.tilo.notes".into(),
        open: Some(tilo_app_launch::Open::File("plan.md".into())),
    };
    assert!(
        window_opens(&path, None, true).is_err(),
        "a hosted window is handed no path"
    );
    // A link is the text a hosted window's `open-link` shows, never a path its process reads.
    let link = Launch::Package {
        app: "so.tilo.tube".into(),
        open: Some(tilo_app_launch::Open::Uri("tube:watch?v=abc".into())),
    };
    let opens = window_opens(&link, None, true).expect("a hosted window opens a link");
    assert_eq!(opens.link.as_deref(), Some("tube:watch?v=abc"));
    assert_eq!(opens.open, None, "a link is no file path");
    // A window of an app that holds its data takes the link as the one argument it opens with.
    assert_eq!(
        window_opens(&link, None, false)
            .expect("a window of an app that holds its data")
            .open
            .as_deref(),
        Some("tube:watch?v=abc")
    );
}

/// A hosted app opened on a file of the person's is handed the file's content and name, never a
/// path its sandbox does not have: the bytes are kept in the device's store under the app's
/// scope, where the app's process reads them, and the launch names them by their address.
#[cfg(target_os = "linux")]
#[test]
fn a_hosted_launch_hands_a_file_of_the_persons_as_content() {
    let state = tempfile::tempdir().unwrap();
    let socket = state.path().join("blobs.sock");
    let _media = tilo_runtime::profile::MediaHost::start(&state.path().join("store"), &socket)
        .expect("the device serves its content");
    let content = crate::record_content::open(Some(socket));
    let apps = apps();
    apps.lend_record_content(std::sync::Arc::clone(&content));
    let home = tempfile::tempdir().unwrap();
    let plan = home.path().join("plan.md");
    std::fs::write(&plan, b"# Plan\n").unwrap();
    let launch = Launch::Package {
        app: "so.tilo.notes".to_owned(),
        open: Some(tilo_app_launch::Open::File(plan)),
    };

    let handed = apps
        .hosted_launch(&launch, WORKSPACE)
        .expect("the file is kept for the app");
    let Launch::Content { app, hash, name } = handed.as_ref() else {
        panic!("a hosted launch opens the file as content: {handed:?}");
    };
    assert_eq!(app, "so.tilo.notes");
    assert_eq!(hash, &tilo_content::hash_bytes(b"# Plan\n"));
    assert_eq!(name.as_deref(), Some("plan.md"));
    assert_eq!(
        content.read(WORKSPACE, app, hash).as_deref(),
        Some(&b"# Plan\n"[..]),
        "the app's process reads the bytes the launch named"
    );

    // A folder is no file an app reads: it is left for the window to refuse.
    let launch = Launch::Package {
        app: "so.tilo.notes".to_owned(),
        open: Some(tilo_app_launch::Open::File(home.path().to_path_buf())),
    };
    assert!(matches!(
        apps.hosted_launch(&launch, WORKSPACE).unwrap().as_ref(),
        Launch::Package { .. }
    ));
}

/// A launch the daemon decides before the person asks for it is kept without waking a pass of
/// the loop: the answer asks for the next app on the runtime that carries the link, and the open
/// that takes a decision made asks the daemon for none. A pass drawn for a decision is a frame an
/// open waits behind, on the pass that takes its press and on the one that shows its window.
#[cfg(target_os = "linux")]
#[test]
fn a_decision_made_ahead_wakes_no_pass_and_the_open_takes_it() {
    let daemon = crate::daemon_fixture::TestDaemon::deciding();
    let launches = std::sync::Arc::new(crate::Launches::default());
    let launchable = |app: &str| tilo_broker_core::services::LaunchableApplication {
        package_id: app.to_owned(),
        display_name: app.to_owned(),
        unconfined: false,
        offers: Vec::new(),
        capabilities: Vec::new(),
        surface: None,
    };
    launches.watching(crate::lists::Lists::fixed(crate::lists::AppLists {
        launchable: vec![launchable("so.tilo.chat"), launchable("so.tilo.notes")],
        ..crate::lists::AppLists::default()
    }));
    launches.link(daemon.shell_client());
    let wakes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counting = std::sync::Arc::clone(&wakes);
    launches.waking(std::sync::Arc::new(move || {
        counting.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }));

    launches.decide_ahead(WORKSPACE);
    tilo_test_env::wait_for("both of the workspace's apps decided ahead", || {
        (launches.decided_ahead() == 2).then_some(())
    });
    assert_eq!(
        wakes.load(std::sync::atomic::Ordering::Relaxed),
        0,
        "the daemon's answers ask for the next app on the runtime, never for a pass"
    );

    // The open takes the decision made: the daemon is asked nothing for it.
    let ask = runtime_collab::wire::shell::LaunchAsk {
        window: Some(11),
        ..runtime_collab::wire::shell::LaunchAsk::package("so.tilo.chat", WORKSPACE)
    };
    match launches
        .order(ask)
        .expect("the session has the daemon's link")
    {
        crate::launches::Decision::Ordered(order) => assert_eq!(order.app, "so.tilo.chat"),
        crate::launches::Decision::Deciding(_) => {
            panic!("the open waited on a decision already made")
        }
    }
    assert_eq!(
        wakes.load(std::sync::atomic::Ordering::Relaxed),
        0,
        "the open took the decision without a pass either"
    );
}

/// The notices a session told, as a test reads them back.
#[derive(Clone, Default)]
struct Told(std::rc::Rc<std::cell::RefCell<Vec<crate::platform::notice::Notice>>>);

impl crate::platform::notice::Notices for Told {
    fn show(&self, notice: &crate::platform::notice::Notice) {
        self.0.borrow_mut().push(notice.clone());
    }

    fn withdraw(&self, _tag: &str) {}
}

/// Install the package `app` in `home`'s own app store, as the device's daemon installs one: the
/// store the environment names holds a single entry, whose payload the launcher would start.
fn install_reader(home: &mut tilo_test_env::TestHome, app: &str) {
    use std::fmt::Write as _;
    let store = home.data().join("tilo-apps");
    let payload = store.join("payload").join(app);
    std::fs::create_dir_all(payload.join("bin")).expect("the package's directory");
    let manifest = payload.join("manifest.toml");
    std::fs::write(
        &manifest,
        format!(
            "[package]\n\
             id = \"{app}\"\n\
             version = \"1.0.0\"\n\
             kind = \"app\"\n\
             name = \"Reader\"\n\
             \n\
             [publisher]\n\
             identity = \"ed25519:{key}\"\n\
             signature = \"\"\n\
             \n\
             [sandbox]\n\
             namespaces = [\"user\"]\n\
             seccomp = \"tilo-default\"\n\
             landlock = \"strict\"\n\
             \n\
             [sandbox.net]\n\
             mode = \"off\"\n\
             \n\
             [entrypoint]\n\
             bin = \"bin/app\"\n\
             type = \"gui\"\n",
            key = "11".repeat(32),
        ),
    )
    .expect("the package's manifest");
    let mut registry = String::new();
    writeln!(
        registry,
        "[[entry]]\nid = \"{app}\"\nversion = \"1.0.0\"\n\
         payload_root = \"{payload}\"\nmanifest_path = \"{manifest}\"\n",
        payload = payload.display(),
        manifest = manifest.display(),
    )
    .expect("a registry row is written into a string");
    std::fs::write(store.join("registry.toml"), registry).expect("the app registry");
    let none = home.data().join("no-system-apps");
    let none_payloads = home.data().join("no-system-payloads");
    std::fs::create_dir_all(&none).expect("an empty system store");
    std::fs::create_dir_all(&none_payloads).expect("an empty system payload store");
    home.env()
        .set("TILO_APPS_DATA_DIR", &store)
        .set("TILO_APPS_SYSTEM_DIR", &none)
        .set("TILO_APPS_SYSTEM_PAYLOAD_DIR", &none_payloads);
}

/// The workspace `workspace` grants `app` `folders`, as the person granted them: one grant per
/// folder, through the app, and nothing else.
fn grant_folders(
    desktop: &ShellDesktop,
    workspace: &str,
    app: &str,
    folders: &[(&Path, tilo_capabilities::Access)],
) {
    use tilo_action_policy::Grantee;
    use tilo_capabilities::{CapOverride, Scope};
    let sandbox: Vec<CapOverride> = folders
        .iter()
        .map(|(path, access)| {
            CapOverride::grant(
                Grantee::person("ada"),
                Scope::FsPath(path.display().to_string()),
                *access,
            )
            .through(app)
        })
        .collect();
    desktop.with_policy(|policy| {
        let handle = policy.handle();
        let mut shared = handle.shared.borrow_mut();
        let held = shared
            .tree
            .workspaces
            .iter_mut()
            .find(|held| held.id().to_string() == workspace)
            .expect("the shell holds the workspace");
        held.sandbox = sandbox;
    });
}

/// A folder the workspace stops granting an app is gone from the app that runs: a sandbox cannot
/// lose a bind it was started with, so the app closes and starts again from the grants the
/// workspace holds now, and the person is told which folder it was.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one app's whole flow, from its start to what follows the workspace taking a folder"
)]
fn a_folder_the_workspace_stops_granting_takes_the_running_app_with_it() {
    const APP: &str = "so.tilo.reader";
    let mut home = tilo_test_env::TestHome::new().expect("a home");
    install_reader(&mut home, APP);
    let granted = home.home().join("granted");
    let kept = home.home().join("kept");
    for folder in [&granted, &kept] {
        std::fs::create_dir_all(folder).expect("the person's folder");
    }
    // The launcher this session starts packages through: what it runs is no part of what this
    // proves, so it waits while the test reads what it was handed.
    let launcher =
        tilo_test_env::stand_in(home.home().join("tilo-launcher"), "hold\n").expect("a launcher");
    let apps = Apps::with_launcher(
        SessionEnvironment::from_process(),
        None,
        Some(launcher.path().to_owned()),
    );
    let told = Told::default();
    apps.answer_notices_with(std::rc::Rc::new(told.clone()));
    let workspace_id = tilo_desktop_model::WorkspaceId::from_u128(1);
    let workspace = workspace_id.to_string();
    let desktop = crate::platform::surfaces::desktop(workspace_id, 7);
    desktop.with_policy(|policy| policy.set_viewport_width(1200.0));
    apps.attach(desktop.clone());
    grant_folders(
        &desktop,
        &workspace,
        APP,
        &[
            (&granted, tilo_capabilities::Access::Write),
            (&kept, tilo_capabilities::Access::Read),
        ],
    );
    // The folders the launch that starts now is bound with, where the launcher reads them: what
    // planning writes and the launcher mounts.
    let caps = apps
        .workspace_named(&workspace)
        .directory
        .join(format!("launch-{APP}.json"));
    let bound = |caps: &Path| {
        launcher::capabilities::granted_folders(
            APP,
            &launcher::capabilities::load_capability_file(caps).sandbox,
            None,
        )
    };

    let started = apps
        .start_at(
            &Launch::Package {
                app: APP.to_owned(),
                open: None,
            },
            &apps.workspace_named(&workspace),
            Some(7),
        )
        .expect("the app starts");
    assert!(started, "the app's window is on its way");
    let held = bound(&caps);
    assert!(
        held.iter()
            .any(|folder| folder.path == granted && folder.writable),
        "the app may write the folder the workspace grants it: {held:?}"
    );
    assert!(
        held.iter()
            .any(|folder| folder.path == kept && !folder.writable),
        "the app may read the other: {held:?}"
    );

    // The workspace takes the folder back: its grants stop naming it.
    grant_folders(
        &desktop,
        &workspace,
        APP,
        &[(&kept, tilo_capabilities::Access::Read)],
    );
    apps.follow();
    // The app ended because the workspace took the folder. Its end reaches the session as any
    // launch's does, and the launcher's own end of it may not have been read yet: the test reports
    // it, as it reports any end.
    let held_a_launch = apps
        .state
        .borrow()
        .launched
        .values()
        .any(|launch| launch.app == APP);
    if held_a_launch {
        let id = *apps
            .state
            .borrow()
            .launched
            .iter()
            .find(|(_, launch)| launch.app == APP)
            .map(|(id, _)| id)
            .expect("the launch is recorded");
        apps.state.borrow().spawner.report(Event {
            id,
            app: APP.to_owned(),
            title: "Reader".to_owned(),
            end: End::exited(0),
            killed: false,
            asked_to_end: true,
            said: OutputTail::default(),
        });
        apps.follow();
    }
    let restarted = bound(&caps);
    assert!(
        !restarted.iter().any(|folder| folder.path == granted),
        "the app starts again bound with no grant on the folder the workspace took: {restarted:?}"
    );
    assert!(
        restarted.iter().any(|folder| folder.path == kept),
        "and still reads the folder it keeps: {restarted:?}"
    );
    assert!(
        apps.state
            .borrow()
            .launched
            .values()
            .any(|launch| launch.app == APP),
        "the app is running again"
    );

    let told = told.0.borrow();
    assert_eq!(told.len(), 1, "the person is told once why it restarted");
    assert!(
        told[0].title.contains("Reader"),
        "the notice names the app: {:?}",
        told[0]
    );
    assert!(
        told[0].body.contains(&granted.display().to_string()),
        "the notice names the folder the workspace took: {:?}",
        told[0]
    );
}

/// A folder the workspace takes back after a launch was planned, but before its process starts,
/// is still followed: the folders a launch is bound with are read once, from the grants its own
/// capability file was written with, and a grant taken back in between is one the running app was
/// started with even though the live grants no longer name it.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one app's whole flow, from its planning to what follows the workspace taking a folder"
)]
fn a_folder_taken_between_planning_and_start_is_still_followed() {
    const APP: &str = "so.tilo.reader";
    let mut home = tilo_test_env::TestHome::new().expect("a home");
    install_reader(&mut home, APP);
    let granted = home.home().join("granted");
    let kept = home.home().join("kept");
    for folder in [&granted, &kept] {
        std::fs::create_dir_all(folder).expect("the person's folder");
    }
    let launcher =
        tilo_test_env::stand_in(home.home().join("tilo-launcher"), "hold\n").expect("a launcher");
    let apps = Apps::with_launcher(
        SessionEnvironment::from_process(),
        None,
        Some(launcher.path().to_owned()),
    );
    let told = Told::default();
    apps.answer_notices_with(std::rc::Rc::new(told.clone()));
    let workspace_id = tilo_desktop_model::WorkspaceId::from_u128(1);
    let workspace = workspace_id.to_string();
    let desktop = crate::platform::surfaces::desktop(workspace_id, 7);
    desktop.with_policy(|policy| policy.set_viewport_width(1200.0));
    apps.attach(desktop.clone());
    grant_folders(
        &desktop,
        &workspace,
        APP,
        &[
            (&granted, tilo_capabilities::Access::Write),
            (&kept, tilo_capabilities::Access::Read),
        ],
    );
    // The folders the launcher reads from the file planning writes for the launch.
    let caps = apps
        .workspace_named(&workspace)
        .directory
        .join(format!("launch-{APP}.json"));
    let bound = |caps: &Path| {
        launcher::capabilities::granted_folders(
            APP,
            &launcher::capabilities::load_capability_file(caps).sandbox,
            None,
        )
    };

    let launch = Launch::Package {
        app: APP.to_owned(),
        open: None,
    };
    let held = apps.workspace_named(&workspace);
    let (planned, folders) = match apps.plan(&launch, &held, false, Some(7)) {
        Ok(Planning::Planned(planned, folders)) => (planned, folders),
        Ok(Planning::Deciding(_)) => panic!("the session decides its own launches"),
        Err(error) => panic!("the launch is planned: {error}"),
    };
    assert!(
        bound(&caps).iter().any(|folder| folder.path == granted),
        "the launch's capability file names the folder the workspace granted when it was planned"
    );

    // The workspace takes the folder back before the process starts: the file the launcher reads
    // still names it, and so does what the session recorded of the launch.
    grant_folders(
        &desktop,
        &workspace,
        APP,
        &[(&kept, tilo_capabilities::Access::Read)],
    );
    apps.spawn(
        &planned,
        folders,
        Some(&launch.id()),
        &workspace,
        Some(7),
        None,
        None,
    )
    .expect("the launch starts");

    apps.follow();
    // A launch's end reaches the session as any launch's does, and the launcher's own end of it
    // may not have been read yet: the test reports it, as it reports any end.
    let running = {
        let state = apps.state.borrow();
        state
            .launched
            .iter()
            .find(|(_, launch)| launch.app == APP)
            .map(|(id, _)| *id)
    };
    if let Some(id) = running {
        apps.state.borrow().spawner.report(Event {
            id,
            app: APP.to_owned(),
            title: "Reader".to_owned(),
            end: End::exited(0),
            killed: false,
            asked_to_end: true,
            said: OutputTail::default(),
        });
        apps.follow();
    }
    assert!(
        apps.state
            .borrow()
            .launched
            .values()
            .any(|launch| launch.app == APP),
        "the app starts again, as the folder it was bound with is gone"
    );
    let restarted = bound(&caps);
    assert!(
        !restarted.iter().any(|folder| folder.path == granted),
        "the launch that starts again is bound with the live grants: {restarted:?}"
    );
    assert!(
        restarted.iter().any(|folder| folder.path == kept),
        "and still reads the folder it keeps: {restarted:?}"
    );
    let told = told.0.borrow();
    assert_eq!(told.len(), 1, "the person is told why it restarted");
    assert!(
        told[0].body.contains(&granted.display().to_string()),
        "the notice names the folder the workspace took: {:?}",
        told[0]
    );
}
