//! A session whose device's daemon answers slowly goes on drawing and answering: its loop never
//! waits for the daemon, so a frame, an app's request and a tool's question are answered while
//! the daemon is busy.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use tilo_desktop_model::{Layout, Workspace, WorkspaceId};

use crate::daemon_fixture::TestDaemon;
use crate::quiet_daemon::QuietDaemon;

/// The workspace the person works in.
const STUDIO: &str = "8b0e8f5e-6c1f-4f4e-9d4a-1f2e3d4c5b6a";

/// The daemon is busy and answers nothing; the person changes their shell meanwhile, and a tool
/// asks the session which windows it shows. Every pass ends at once, and the question is
/// answered while the daemon still says nothing.
#[test]
fn a_session_answers_while_its_daemon_is_busy() {
    let home = tilo_test_env::TestHome::new().expect("a home");
    let daemon = TestDaemon::holding(&[STUDIO]);
    let person = hex::encode(daemon.certificate().user_public_key);
    let (quiet, shell_link) = QuietDaemon::link(&daemon);
    let control = home.runtime().join("test-control.sock");
    let mut session = crate::Session::headless(
        crate::Options {
            person: person.clone(),
            presentation: ui::headless::fixture_runner_inputs,
            collab: false,
            state: Some(home.state().to_path_buf()),
            shell_link: Some(shell_link),
            test_control: Some(control.clone()),
            ..crate::Options::default()
        },
        &[tilo_compositor::OutputConfig::new("HEADLESS-1", 1280, 800)],
    )
    .expect("a session");
    let mut studio = Workspace::new(
        WorkspaceId::parse(STUDIO).expect("a workspace id"),
        "Studio",
    );
    studio.policy.set_owner(person);
    session.handle().replace_tree(Layout {
        active: studio.id(),
        workspaces: vec![studio.clone()],
        ..Layout::default()
    });
    for _ in 0..20 {
        session.step(Duration::from_millis(10)).expect("a turn");
    }

    // From here the daemon answers nothing; a pass that waited for it would wait as long as the
    // test lets it, and the time shows.
    quiet.quiet();
    let quiet = std::sync::Arc::new(quiet);
    let (ease, eased) = std::sync::mpsc::channel::<()>();
    let easing = {
        let quiet = std::sync::Arc::clone(&quiet);
        std::thread::spawn(move || {
            let _ = eased.recv_timeout(Duration::from_secs(20));
            quiet.answer();
        })
    };

    // The person makes the workspace their own: a strip of it, which the layout writes.
    let mut changed = studio;
    changed.strips = vec![tilo_desktop_model::Strip::new(
        tilo_desktop_model::StripId(1),
        "Main",
    )];
    session.handle().replace_tree(Layout {
        active: changed.id(),
        workspaces: vec![changed],
        ..Layout::default()
    });

    let (answer, answered) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut stream = UnixStream::connect(&control).expect("the test-control socket");
        stream
            .write_all(b"{\"op\":\"windows\"}\n")
            .expect("the socket takes the question");
        let mut line = String::new();
        let read = BufReader::new(stream).read_line(&mut line);
        let _ = answer.send(read.map(|_| line));
    });
    let asked = Instant::now();
    let mut longest = Duration::ZERO;
    let line = loop {
        let pass = Instant::now();
        session.step(Duration::from_millis(10)).expect("a turn");
        longest = longest.max(pass.elapsed());
        if let Ok(line) = answered.try_recv() {
            break line.expect("the session answers");
        }
        assert!(
            asked.elapsed() < Duration::from_secs(5),
            "the session did not answer while its daemon was busy (its longest pass took \
             {longest:?})"
        );
    };
    assert!(
        longest < Duration::from_secs(1),
        "a pass waited {longest:?} for a busy daemon"
    );
    let answer: serde_json::Value = serde_json::from_str(&line).expect("a JSON answer");
    assert!(
        answer.pointer("/answer/windows").is_some(),
        "it answered which windows it shows: {answer}"
    );

    drop(ease);
    easing.join().expect("the daemon eases");
}

/// The person's own settings section the tests change: the appearance, kept in their own
/// workspace.
const APPEARANCE: &str = "appearance";

/// A session on `daemon`'s person, reaching it through `shell_link`, with its control socket in
/// `home`'s runtime directory: the device's identity served, and the person's own workspace founded, so the
/// session keeps the person's settings there.
fn person_session(
    home: &tilo_test_env::TestHome,
    daemon: &TestDaemon,
    shell_link: std::os::fd::OwnedFd,
    answers_within: Option<Duration>,
) -> crate::Session {
    crate::Session::headless(
        crate::Options {
            person: hex::encode(daemon.certificate().user_public_key),
            presentation: ui::headless::fixture_runner_inputs,
            collab: false,
            state: Some(home.state().to_path_buf()),
            shell_link: Some(shell_link),
            test_control: Some(home.runtime().join("test-control.sock")),
            daemon_answers_within: answers_within,
            ..crate::Options::default()
        },
        &[tilo_compositor::OutputConfig::new("HEADLESS-1", 1280, 800)],
    )
    .expect("a session")
}

/// The person as their settings name who made a change: what a step of theirs is found by.
fn persons_actor(daemon: &TestDaemon) -> String {
    let person =
        tilo_member_types::PersonId::parse(&hex::encode(daemon.certificate().user_public_key))
            .expect("the person's id");
    serde_json::to_string(&tilo_actions::Actor::Member(
        tilo_actions::MemberId::person(person),
    ))
    .expect("an actor")
}

/// The person's appearance as the daemon keeps it in their own workspace, asked of the daemon
/// itself and not through the session's link.
fn kept_appearance(daemon: &TestDaemon) -> Option<serde_json::Value> {
    use collab_types::store::wire::{Command, Reply};
    use runtime_collab::wire::shell::{ShellCall, ShellReply};
    let certificate = daemon.certificate();
    let address = settings_store::placement::address(
        APPEARANCE,
        None,
        &hex::encode(certificate.device_public_key),
    );
    let command = serde_json::to_string(&Command::Content {
        kind: address.kind,
        id: address.id,
    })
    .expect("a command");
    let reply = daemon.shell().ask_blocking(ShellCall::Resources {
        workspace: crate::session_settings::persons_workspace(&certificate.user_public_key),
        app: settings_store::workspace::SURFACE_APP.to_owned(),
        command,
    });
    let Ok(ShellReply::Resources(Ok(answer))) = reply else {
        return None;
    };
    match serde_json::from_str(&answer).ok()? {
        Reply::Content(content) => content,
        _ => None,
    }
}

/// The settings this process reads: the session's, installed as it started.
fn settings() -> std::sync::Arc<dyn settings_store::SettingsSource> {
    settings_store::source().expect("the session installed its settings")
}

/// Ask the session's control socket which windows it shows, on a thread of its own: what a tool
/// asks while the session is busy. The answer, as the socket gave it.
fn ask_windows(control: std::path::PathBuf) -> std::sync::mpsc::Receiver<String> {
    let (answer, answered) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut stream = UnixStream::connect(&control).expect("the test-control socket");
        stream
            .write_all(b"{\"op\":\"windows\"}\n")
            .expect("the socket takes the question");
        let mut line = String::new();
        if BufReader::new(stream).read_line(&mut line).is_ok() {
            let _ = answer.send(line);
        }
    });
    answered
}

/// Step `session` until `done` holds, keeping the longest pass: a pass that waited on the daemon
/// shows in it. Fails with `what` once the test's patience is spent.
fn step_until(
    session: &mut crate::Session,
    what: &str,
    longest: &mut Duration,
    mut done: impl FnMut(&mut crate::Session) -> bool,
) {
    let deadline = tilo_test_env::hang_deadline();
    while !done(session) {
        assert!(
            Instant::now() < deadline,
            "{what} (the longest pass took {longest:?})"
        );
        let pass = Instant::now();
        session.step(Duration::from_millis(10)).expect("a turn");
        *longest = (*longest).max(pass.elapsed());
    }
}

/// Let `quiet` answer again `after` the first call it kept unanswered, unless the test let it
/// first: a session whose loop waited on the daemon gets its answer then, and the time it waited
/// shows in its longest pass.
fn answer_after(
    quiet: &std::sync::Arc<QuietDaemon>,
    after: Duration,
) -> std::sync::mpsc::Sender<()> {
    let (let_go, waited) = std::sync::mpsc::channel::<()>();
    let quiet = std::sync::Arc::clone(quiet);
    std::thread::spawn(move || {
        let mut first = None;
        while waited.recv_timeout(Duration::from_millis(50))
            == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            if quiet.unanswered() == 0 {
                continue;
            }
            let since = *first.get_or_insert_with(Instant::now);
            if since.elapsed() >= after {
                break;
            }
        }
        quiet.answer();
    });
    let_go
}

/// The daemon answers nothing of the person's settings as the session takes them up in their own
/// workspace. The session goes on: every pass ends at once, a tool's question is answered, and the
/// settings it shows stay as they were. Once the daemon answers, what the person set meanwhile
/// reaches their workspace.
#[test]
fn a_session_goes_on_while_its_daemon_does_not_answer_its_settings() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut home = tilo_test_env::TestHome::new().expect("a home");
    let daemon = TestDaemon::start();
    daemon.serve_identity(&mut home);
    daemon.found_person_workspace();
    let (quiet, shell_link) = QuietDaemon::link(&daemon);
    quiet.quiet_on(crate::quiet_daemon::settings_command);
    let quiet = std::sync::Arc::new(quiet);
    let let_go = answer_after(&quiet, Duration::from_secs(8));
    let mut session = person_session(&home, &daemon, shell_link, None);
    let before = settings().load();

    // The session's first passes start it up and are not what is measured: from the pass that
    // asked the daemon for the person's settings on, every pass counts, that one included.
    let mut longest = Duration::ZERO;
    let deadline = tilo_test_env::hang_deadline();
    while quiet.unanswered() == 0 {
        assert!(
            Instant::now() < deadline,
            "the session asked the daemon for the person's settings"
        );
        let pass = Instant::now();
        session.step(Duration::from_millis(10)).expect("a turn");
        if quiet.unanswered() > 0 {
            longest = pass.elapsed();
        }
    }
    // The person changes their appearance while the daemon still says nothing.
    settings()
        .update_section_by(
            APPEARANCE,
            serde_json::Map::from_iter([("mode".to_owned(), serde_json::json!("dark"))]),
            &settings_store::ChangeOrigin::action("settings.appearance/set-mode")
                .by(persons_actor(&daemon)),
        )
        .expect("the change is kept");
    let answered = ask_windows(home.runtime().join("test-control.sock"));
    let mut line = None;
    step_until(
        &mut session,
        "the session answered its control socket while its daemon said nothing",
        &mut longest,
        |_| {
            line = answered.try_recv().ok();
            line.is_some()
        },
    );
    assert!(
        longest < Duration::from_secs(1),
        "a pass waited {longest:?} on a daemon that did not answer the settings"
    );
    let answer: serde_json::Value =
        serde_json::from_str(&line.expect("an answer")).expect("a JSON answer");
    assert!(
        answer.pointer("/answer/windows").is_some(),
        "it answered which windows it shows: {answer}"
    );
    let mut shown = before;
    settings_store::merge_section(
        &mut shown,
        APPEARANCE,
        serde_json::Map::from_iter([("mode".to_owned(), serde_json::json!("dark"))]),
    );
    assert_eq!(
        settings().load(),
        shown,
        "the settings shown are what they were, with the person's change over them"
    );
    assert_eq!(
        kept_appearance(&daemon),
        None,
        "nothing reached the workspace yet"
    );

    // The daemon answers: what the person set reaches their workspace.
    drop(let_go);
    step_until(
        &mut session,
        "the person's change reached their workspace once the daemon answered",
        &mut longest,
        |_| {
            kept_appearance(&daemon)
                .is_some_and(|kept| kept.get("mode") == Some(&serde_json::json!("dark")))
        },
    );
}

/// A session keeping the person's settings in their own workspace, with their appearance set to
/// dark there: what the undo tests take back.
fn dark_in_the_workspace(
    answers_within: Option<Duration>,
) -> (
    tilo_test_env::TestHome,
    TestDaemon,
    std::sync::Arc<QuietDaemon>,
    crate::Session,
) {
    let mut home = tilo_test_env::TestHome::new().expect("a home");
    let daemon = TestDaemon::start();
    daemon.serve_identity(&mut home);
    daemon.found_person_workspace();
    let (quiet, shell_link) = QuietDaemon::link(&daemon);
    let mut session = person_session(&home, &daemon, shell_link, answers_within);
    settings()
        .update_section_by(
            APPEARANCE,
            serde_json::Map::from_iter([("mode".to_owned(), serde_json::json!("dark"))]),
            &settings_store::ChangeOrigin::action("settings.appearance/set-mode")
                .by(persons_actor(&daemon)),
        )
        .expect("the change is kept");
    let mut longest = Duration::ZERO;
    step_until(
        &mut session,
        "the person's appearance reached their workspace",
        &mut longest,
        |_| {
            kept_appearance(&daemon)
                .is_some_and(|kept| kept.get("mode") == Some(&serde_json::json!("dark")))
        },
    );
    (home, daemon, std::sync::Arc::new(quiet), session)
}

/// The person takes back their appearance while the daemon answers nothing of their settings.
/// Asking the step returns at once and the session goes on answering; once the daemon answers,
/// the step is taken in their workspace.
#[test]
fn an_undo_of_a_setting_never_waits_on_the_daemon() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (home, daemon, quiet, mut session) = dark_in_the_workspace(None);
    quiet.quiet_on(crate::quiet_daemon::settings_command);
    let let_go = answer_after(&quiet, Duration::from_secs(8));

    let asked = Instant::now();
    assert!(
        settings()
            .step(APPEARANCE, None, true, &[persons_actor(&daemon)])
            .expect("the step is asked"),
        "the step is asked"
    );
    let took = asked.elapsed();
    assert!(
        took < Duration::from_secs(1),
        "asking the step waited {took:?} on a daemon that did not answer"
    );
    let answered = ask_windows(home.runtime().join("test-control.sock"));
    let mut longest = Duration::ZERO;
    step_until(
        &mut session,
        "the session asked the daemon for the step",
        &mut longest,
        |_| quiet.unanswered() > 0,
    );
    step_until(
        &mut session,
        "the session answered its control socket while the step waited",
        &mut longest,
        |_| answered.try_recv().is_ok(),
    );
    assert!(
        longest < Duration::from_secs(1),
        "a pass waited {longest:?} while the step waited on the daemon"
    );
    assert!(
        kept_appearance(&daemon)
            .is_some_and(|kept| kept.get("mode") == Some(&serde_json::json!("dark"))),
        "the workspace still holds the appearance while the daemon says nothing"
    );

    drop(let_go);
    step_until(
        &mut session,
        "the step was taken in the person's workspace once the daemon answered",
        &mut longest,
        |_| kept_appearance(&daemon).is_none_or(|kept| kept.get("mode").is_none()),
    );
    step_until(
        &mut session,
        "the session's settings show the step taken",
        &mut longest,
        |_| {
            settings()
                .load()
                .get(APPEARANCE)
                .and_then(|appearance| appearance.get("mode"))
                .is_none()
        },
    );
}

/// The person takes back their appearance and the daemon never answers: the session stops waiting
/// at its deadline and tells them the change was not made, and goes on.
#[test]
fn an_undo_the_daemon_never_answers_is_told_and_the_session_goes_on() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (home, daemon, quiet, mut session) = dark_in_the_workspace(Some(Duration::from_secs(2)));
    quiet.quiet_on(crate::quiet_daemon::settings_command);

    assert!(
        settings()
            .step(APPEARANCE, None, true, &[persons_actor(&daemon)])
            .expect("the step is asked"),
        "the step is asked"
    );
    let unanswered =
        crate::notices::settings_not_changed_notice(&settings_store::DeferredFailure {
            sections: vec![APPEARANCE.to_owned()],
            error: tilo_session_client::daemon_documents::DID_NOT_ANSWER.to_owned(),
        });
    let mut longest = Duration::ZERO;
    step_until(
        &mut session,
        "the person was told the step was not taken",
        &mut longest,
        |session| {
            let notifications = session.notifications();
            let log = notifications.log();
            log.active()
                .iter()
                .chain(log.history())
                .any(|notification| {
                    notification.title == unanswered.title && notification.body == unanswered.body
                })
        },
    );
    assert!(
        longest < Duration::from_secs(1),
        "a pass waited {longest:?} on a daemon that never answered"
    );
    let answered = ask_windows(home.runtime().join("test-control.sock"));
    step_until(
        &mut session,
        "the session answers its control socket after the daemon failed to",
        &mut longest,
        |_| answered.try_recv().is_ok(),
    );
    assert!(
        kept_appearance(&daemon)
            .is_some_and(|kept| kept.get("mode") == Some(&serde_json::json!("dark"))),
        "the workspace keeps the appearance the step did not take back"
    );
}
