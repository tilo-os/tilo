//! The lock across a restart of the session: a session that was left locked comes back locked,
//! takes what the person types as it comes up, and only the right password lifts it.

use super::lock::{
    GONE_QUIET, WRONG_PASSWORD, left_alone, pictures, private_home, type_and_enter, until_drawn,
};
use super::*;

use tilo_session::AppSocket;

/// The login's record says the session before this one was left locked: the one that starts comes
/// back locked, and only an ordered end publishes a state the next start recovers.
#[test]
fn a_session_left_locked_comes_back_locked() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let request = home.path().join("logout-request");
    // What a session that was killed leaves behind: the armed record, never published.
    let killed = tilo_session::recovery::Recovery::begin(&request).expect("a record");
    drop(killed);

    let recovered = |home: &tempfile::TempDir| {
        let recovery = tilo_session::recovery::Recovery::begin(&request).expect("a record");
        assert!(
            recovery.starts_locked(),
            "a session left locked is recovered locked"
        );
        crate::common::headless_on(
            &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
            Options {
                user: "ada".to_owned(),
                verifier: std::sync::Arc::new(Sesame),
                collab: false,
                app_socket: AppSocket::At(home.path().join("collab.sock")),
                recovery: Some(recovery),
                ..Options::default()
            },
        )
    };

    let mut session = recovered(&home);
    assert!(
        session.compositor().session_locked(),
        "the session starts with the lock it was left with"
    );
    assert!(
        !session.compositor().lock_drawn(),
        "the lock screen has not started before the session steps"
    );
    let before = pictures(&mut session, &[DISPLAY]);
    pump(&mut session, &mut [], |session, _| {
        session.compositor().lock_drawn()
    });
    // The person sees the lock screen, and nothing of the shell, until they unlock it.
    assert!(
        publisher(&session, "overview").is_none(),
        "the recovered lock withholds the desktop's actions"
    );
    until_drawn(&mut session, &[DISPLAY], &before);
    // It ends as it was: the next start still comes back locked.
    session.run(|_| true).expect("an ordered end");
    drop(session);
    let again = tilo_session::recovery::Recovery::begin(&request).expect("a record");
    assert!(
        again.starts_locked(),
        "a session that ended locked leaves the next one locked"
    );
    drop(again);

    // The next one unlocks with the right password, and its ordered end is what the one after it
    // recovers.
    let mut session = recovered(&home);
    let before = pictures(&mut session, &[DISPLAY]);
    pump(&mut session, &mut [], |session, _| {
        session.compositor().lock_drawn()
    });
    until_drawn(&mut session, &[DISPLAY], &before);
    type_and_enter(&mut session, "sesame");
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().locked()
    });
    session.run(|_| true).expect("an ordered end");
    drop(session);
    let after = tilo_session::recovery::Recovery::begin(&request).expect("a record");
    assert!(
        !after.starts_locked(),
        "a session that ended unlocked leaves the next one unlocked"
    );
}

/// A desktop that comes back locked after an in-place restart takes what the person types as it
/// comes up, and their password after the lock went quiet: no timing of keys against the restart
/// shuts them out of their session.
#[test]
fn a_session_back_locked_takes_keys_typed_as_it_comes_up_and_the_password_after_quiet() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let request = home.path().join("logout-request");
    drop(tilo_session::recovery::Recovery::begin(&request).expect("the lock state"));
    let recovery = tilo_session::recovery::Recovery::begin(&request).expect("the lock state");
    assert!(recovery.starts_locked(), "the restart comes back locked");
    let mut session = crate::common::headless_on(
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        Options {
            user: "ada".to_owned(),
            verifier: std::sync::Arc::new(Sesame),
            collab: false,
            app_socket: AppSocket::At(home.path().join("collab.sock")),
            recovery: Some(recovery),
            ..Options::default()
        },
    );
    let before = pictures(&mut session, &[DISPLAY]);
    // The person was typing when the desktop restarted: their keys land on the lock as it comes.
    type_and_enter(&mut session, "wrong");
    pump(&mut session, &mut [], |session, _| {
        let reading = session
            .read("lock")
            .expect("the session publishes the lock");
        reading["error"].as_str() == Some(WRONG_PASSWORD)
    });
    until_drawn(&mut session, &[DISPLAY], &before);
    left_alone(&mut session, GONE_QUIET);
    type_and_enter(&mut session, "sesame");
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().locked()
    });
}
