//! The person whose computer this is opens their own shell from Terminal: the device asks them
//! the first time, on the card every question of theirs is answered on, and keeps what they
//! answer. The daemon is the real one and its shell runtime's supervisor serves here, so the shell
//! that opens is this computer's own login shell.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed unwrap or assertion in a test is its assertion"
)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use tilo_action_policy::Answer;
use tilo_action_types::Lifetime;
use tilo_actions::remote::asked::{AskedBy, Offer, Resolve};
use tilo_actions::remote::shell::ShellOpen;
use tilo_actions::remote::{ActionCallError, Caller};
use tilo_capabilities::DeviceCap;
use tilo_test_env::hang_bound;

use crate::device::services::tests::isolated_root;

const TEST: &str =
    "device::host_shells::tests::the_owner_is_asked_for_their_own_shell_and_their_answer_holds";
const TERMINAL: &str = tilo_app_id::apps::TERMINAL;

/// The signed-in person owns this computer, as the files provisioning and sign-in write say: the
/// owner's root key beside the device's, and the person signed in to this account.
fn signed_in_owner(person: [u8; 32]) {
    let paths = tilo_identity::provisioning::collaboration_identity_paths();
    if !paths.user_pubkey.is_file() {
        std::fs::create_dir_all(paths.user_pubkey.parent().unwrap()).unwrap();
        std::fs::write(&paths.user_pubkey, person).unwrap();
    }
    assert_eq!(std::fs::read(&paths.user_pubkey).unwrap(), person);
    let signed_in = tilo_paths::xdg::config_home()
        .unwrap()
        .join("tilo/identity");
    if !signed_in.join("primary.json").is_file() {
        std::fs::create_dir_all(&signed_in).unwrap();
        let record = json!({ "group_public_key": person }).to_string();
        std::fs::write(signed_in.join("primary.json"), record).unwrap();
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one scenario walks the person's three answers"
)]
fn the_owner_is_asked_for_their_own_shell_and_their_answer_holds() {
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    // The login's services bind under this test's own runtime directory.
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("XDG_RUNTIME_DIR", root.join("run"));
    let running = crate::daemon::Running::start(&root).unwrap();
    let daemon = running.services(Duration::from_secs(60)).unwrap();
    let cert = daemon.workspaces().device_cert().clone();
    let socket = crate::device::ush_line::endpoint().path;
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    signed_in_owner(cert.user_public_key);
    let store = ush::Store::at(root.join("ush"));
    let serving = socket.clone();
    std::thread::spawn(move || ush::supervisor::serve(&serving, &store, Path::new("/")));
    let bound = Instant::now() + hang_bound();
    while !socket.exists() {
        assert!(Instant::now() < bound, "the supervisor listens");
        std::thread::sleep(Duration::from_millis(10));
    }
    let source = super::source(&daemon);
    let open = move || {
        let (source, open) = (
            Arc::clone(&source),
            ShellOpen {
                target: json!({ "kind": "host" }),
                cols: 80,
                rows: 24,
                agent: false,
                command: Vec::new(),
                relay_session: None,
                record: None,
                commands: None,
            },
        );
        let (opened, opening) = std::sync::mpsc::channel();
        std::thread::spawn(move || opened.send(source.open("", &open).map(|shell| shell.name)));
        opening
    };
    let asked_store = daemon.workspaces().asked_store().unwrap();
    let person = Caller::authenticated(cert.user_public_key, cert.device_public_key);
    let workspace = tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key);
    let waiting = || asked_store.waiting_in(&workspace);
    // The person answers the card asking for Terminal, with one of its answers or its way out.
    let answer = |opening: &Opening, resolution: Offer, choice: Option<usize>| {
        let bound = Instant::now() + hang_bound();
        let asked = loop {
            let mut waiting = waiting().into_iter();
            if let Some(found) = waiting.find(|it| it.asked.facts.by == terminal()) {
                break found.asked;
            }
            if let Ok(opened) = opening.try_recv() {
                panic!("the person is asked for their own shell, and the open was {opened:?}");
            }
            assert!(
                Instant::now() < bound,
                "the person is asked for their own shell"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(asked.facts.choices, ["Always allow", "Allow once"]);
        assert_eq!(asked.facts.decline.as_deref(), Some("Don't allow"));
        let resolve = Resolve {
            resolution,
            choice,
            ..Resolve::default()
        };
        let answered = asked_store.resolve(&asked.record, &person, &resolve);
        answered.wait_timeout(hang_bound()).map_err(drop).unwrap();
    };
    let given = || {
        daemon
            .apps()
            .device_grants()
            .given(TERMINAL, DeviceCap::HostShell)
    };
    let refused = |opened: Result<String, ActionCallError>| match opened {
        Err(ActionCallError::Refused { reason }) => reason,
        other => panic!("refused, not {other:?}"),
    };

    // The first open asks. Allowed always, the shell opens, and the answer is kept for this
    // computer: the next open asks nothing.
    let opening = open();
    answer(&opening, Offer::Approve, Some(0));
    assert_eq!(opening.recv().unwrap().unwrap(), "host");
    assert_eq!(given(), Some((Answer::Allow, Lifetime::UntilRevoked)));
    assert_eq!(open().recv().unwrap().unwrap(), "host");
    assert!(waiting().is_empty(), "an answer kept asks nothing again");

    // Taken back, it asks again. Allowed once, that one shell opens and nothing is kept.
    assert!(
        daemon
            .apps()
            .device_grants()
            .revoke_here(TERMINAL, DeviceCap::HostShell)
    );
    let opening = open();
    answer(&opening, Offer::Approve, Some(1));
    assert_eq!(opening.recv().unwrap().unwrap(), "host");
    assert_eq!(given(), None);

    // Not allowed, it is refused, and refused from then on without a question, in the words of
    // a shell nobody allowed.
    let opening = open();
    answer(&opening, Offer::Decline, None);
    let declined = refused(opening.recv().unwrap());
    assert_eq!(given(), Some((Answer::Deny, Lifetime::UntilRevoked)));
    assert_eq!(refused(open().recv().unwrap()), declined);
    assert!(waiting().is_empty(), "a refusal kept asks nothing again");
    running.stop().unwrap();
}

/// What an open answers, once it does.
type Opening = std::sync::mpsc::Receiver<Result<String, ActionCallError>>;

/// Who the card says asks: Terminal.
fn terminal() -> AskedBy {
    AskedBy::App {
        app: TERMINAL.to_owned(),
        title: TERMINAL.to_owned(),
        author: None,
    }
}
