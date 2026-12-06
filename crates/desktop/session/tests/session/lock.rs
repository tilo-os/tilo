//! The lock screen as the session shows it: this build's lock view, over the lock's state the
//! session publishes, on every display, taking the person's password back as actions on that
//! resource.
//!
//! These lock the session the way a person does and type into the screen through the compositor:
//! what a person at the machine does. What the
//! screen shows and what it says is read from the session's published resource,
//! which is what any app of the session reads.

use super::readout::readout_saying;
use super::*;

use std::cell::Cell;
use std::path::Path;
use std::time::Instant;

use tilo_session::AppSocket;

/// The resource the session publishes the lock as.
const LOCK: &str = "lock";

/// What the screen says when a password did not unlock.
pub(super) const WRONG_PASSWORD: &str = "wrong_password";

/// One display's refresh, while waiting for the lock screen to draw.
const REFRESH: Duration = Duration::from_millis(16);

/// The key that wakes the lock screen and types nothing into it: shift on its own changes no letter
/// and moves no control.
const WAKING_KEY: u32 = 42;

/// How long a wait may leave the lock screen alone: it goes quiet twenty seconds after the last
/// input, and what it draws then is faded from the screen.
const WAKING_EVERY: Duration = Duration::from_secs(5);

/// Keeps the lock screen awake while a test waits on it: a wait of its own must see what the screen
/// draws, not the quiet it keeps for a person who went away.
struct Waking {
    at: Instant,
}

impl Waking {
    /// A wait, starting now.
    fn new() -> Self {
        Self { at: Instant::now() }
    }

    /// Press the waking key if this wait has left the screen alone a while.
    fn keep(&mut self, session: &mut Session) {
        if self.at.elapsed() >= WAKING_EVERY {
            tap(session, WAKING_KEY);
            self.at = Instant::now();
        }
    }
}

/// Enter, as a US keyboard sends it.
const ENTER: u32 = 28;

/// The keycodes `word` is typed on, as a US keyboard sends them.
fn spelled(word: &str) -> Vec<u32> {
    word.chars()
        .map(|letter| match letter {
            'a' => 30,
            'e' => 18,
            'g' => 34,
            'm' => 50,
            'n' => 49,
            'o' => 24,
            'r' => 19,
            's' => 31,
            'w' => 17,
            other => panic!("the tests type no {other}"),
        })
        .collect()
}

/// Type `word` into the lock screen's field, as the person in front of it does, without pressing
/// Enter: what the field holds stays the screen's.
pub(super) fn type_word(session: &mut Session, word: &str) {
    for keycode in spelled(word) {
        tap(session, keycode);
    }
}

/// Type `word` into the lock screen's field and press Enter, as the person in front of it does.
pub(super) fn type_and_enter(session: &mut Session, word: &str) {
    type_word(session, word);
    tap(session, ENTER);
}

/// A directory for the app wire's socket that only this user reaches: the broker refuses to serve one
/// anybody else could open.
pub(super) fn private_home() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir().expect("a directory to serve the app wire in");
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700))
        .expect("the app wire's directory is this user's");
    root
}

/// A verifier the test answers, so the screen is seen saying it is checking a password while the
/// answer is still on its way.
struct Held {
    answer: std::sync::Mutex<Option<tilo_session::unlock::Verdict>>,
    given: std::sync::Condvar,
}

impl Held {
    fn new() -> Self {
        Self {
            answer: std::sync::Mutex::new(None),
            given: std::sync::Condvar::new(),
        }
    }

    /// Let the check that is waiting answer `verdict` .
    fn answer(&self, verdict: tilo_session::unlock::Verdict) {
        *self.answer.lock().expect("the verifier's answer") = Some(verdict);
        self.given.notify_all();
    }
}

impl tilo_session::unlock::PasswordVerifier for Held {
    fn verify(&self, _user: &str, _password: &str) -> tilo_session::unlock::Verdict {
        let mut answer = self.answer.lock().expect("the verifier's answer");
        while answer.is_none() {
            answer = self.given.wait(answer).expect("the verifier's answer");
        }
        answer.take().expect("the test answered")
    }
}

/// A verifier that checks the actual password, keeps every password it was given, and holds a check
/// open while the test types into the screen: what reaches the session is seen word for word. It
/// counts the checks that run at once, and may take a while over each, as PAM does over a refusal.
#[derive(Default)]
struct Heard {
    given: std::sync::Mutex<Vec<String>>,
    holding: std::sync::Mutex<bool>,
    released: std::sync::Condvar,
    each: Duration,
    running: std::sync::atomic::AtomicUsize,
    most: std::sync::atomic::AtomicUsize,
}

impl Heard {
    /// A verifier that takes `each` over every check.
    fn slow(each: Duration) -> Self {
        Self {
            each,
            ..Self::default()
        }
    }

    /// Hold the checks that start from now on until [`Self::release`].
    fn hold(&self) {
        *self.holding.lock().expect("the verifier's hold") = true;
    }

    /// Let the held checks answer, and every check after them at once.
    fn release(&self) {
        *self.holding.lock().expect("the verifier's hold") = false;
        self.released.notify_all();
    }

    /// The passwords the session was given to check, in order.
    fn given(&self) -> Vec<String> {
        self.given.lock().expect("the verifier's passwords").clone()
    }

    /// The most checks that ran at once.
    fn most_at_once(&self) -> usize {
        self.most.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl tilo_session::unlock::PasswordVerifier for Heard {
    fn verify(&self, _user: &str, password: &str) -> tilo_session::unlock::Verdict {
        use std::sync::atomic::Ordering;
        let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(running, Ordering::SeqCst);
        self.given
            .lock()
            .expect("the verifier's passwords")
            .push(password.to_owned());
        let mut holding = self.holding.lock().expect("the verifier's hold");
        while *holding {
            holding = self.released.wait(holding).expect("the verifier's hold");
        }
        drop(holding);
        std::thread::sleep(self.each);
        self.running.fetch_sub(1, Ordering::SeqCst);
        if password == "sesame" {
            tilo_session::unlock::Verdict::Unlocks
        } else {
            tilo_session::unlock::Verdict::Wrong
        }
    }
}

/// The options a session that locks with its lock screen runs on, `verifier` answering the password
/// it is given.
fn locking_options(
    verifier: std::sync::Arc<dyn tilo_session::unlock::PasswordVerifier>,
) -> Options {
    Options {
        presentation: ui::headless::fixture_runner_inputs,
        user: "ada".to_owned(),
        verifier,
        collab: false,
        ..Options::default()
    }
}

/// A session that starts its lock screen when it locks, serving its services on `socket` and
/// showing on `outputs` .
pub(super) fn lockable_session(
    socket: &Path,
    outputs: &[OutputConfig],
    verifier: std::sync::Arc<dyn tilo_session::unlock::PasswordVerifier>,
) -> Session {
    Session::headless(
        Options {
            app_socket: AppSocket::At(socket.to_path_buf()),
            ..locking_options(verifier)
        },
        outputs,
    )
    .expect("session")
}

/// What the displays show, as a grid each: what the person in front of them sees.
pub(super) fn pictures(session: &mut Session, displays: &[&str]) -> Vec<Vec<f64>> {
    displays
        .iter()
        .map(|display| {
            picture(
                &session
                    .compositor()
                    .screenshot(display)
                    .expect("screenshot"),
            )
        })
        .collect()
}

/// Step the session until the lock screen's frame is on `displays` and is not changing any more.
/// The screen arrives on its own motion: what settles it is the rule [`until_still`] reads — a
/// screen that stopped changing — never a count of turns of the session.
#[track_caller]
pub(super) fn until_drawn(
    session: &mut Session,
    displays: &[&str],
    was: &[Vec<f64>],
) -> Vec<Vec<f64>> {
    let deadline = tilo_test_env::hang_deadline();
    let mut waking = Waking::new();
    loop {
        waking.keep(session);
        let now = session
            .compositor()
            .lock_drawn()
            .then(|| pictures(session, displays));
        let covers = now.as_ref().is_some_and(|now| {
            now.iter()
                .zip(was)
                .all(|(now, was)| apart(now, was) > CLOSE)
        });
        if covers {
            for display in displays {
                until_still(session, display);
            }
            let drawn = pictures(session, displays);
            if drawn
                .iter()
                .zip(was)
                .all(|(now, was)| apart(now, was) > CLOSE)
            {
                return drawn;
            }
        }
        assert!(
            Instant::now() < deadline,
            "the lock screen never drew on {displays:?}"
        );
        session.step(REFRESH).expect("a turn of the session");
    }
}

/// Step the session until `displays` show what `was` showed again, settled: the shell, back.
#[track_caller]
pub(super) fn until_back(
    session: &mut Session,
    displays: &[&str],
    was: &[Vec<f64>],
) -> Vec<Vec<f64>> {
    let deadline = tilo_test_env::hang_deadline();
    let mut settled: Option<Vec<Vec<f64>>> = None;
    loop {
        let now = pictures(session, displays);
        let distances: Vec<f64> = now
            .iter()
            .zip(was)
            .map(|(now, was)| apart(now, was))
            .collect();
        let back = distances.iter().all(|distance| *distance < 24.0);
        if back && settled.as_ref() == Some(&now) {
            return now;
        }
        settled = Some(now);
        assert!(
            Instant::now() < deadline,
            "{displays:?} never showed the shots again: each is {distances:.0?} from its shot, \
             and 24 is close enough"
        );
        session.step(REFRESH).expect("a turn of the session");
    }
}

#[test]
fn a_password_typed_into_the_lock_screen_unlocks_the_session() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let held = std::sync::Arc::new(Held::new());
    let mut session = lockable_session(
        &home.path().join("collab.sock"),
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        std::sync::Arc::clone(&held) as std::sync::Arc<dyn tilo_session::unlock::PasswordVerifier>,
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let shots = pictures(&mut session, &[DISPLAY]);

    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    let locked = until_drawn(&mut session, &[DISPLAY], &shots);
    assert!(
        session.compositor().lock_drawn(),
        "the session locked with its lock screen"
    );
    let colours: std::collections::BTreeSet<Vec<u8>> = session
        .compositor()
        .screenshot(DISPLAY)
        .expect("screenshot")
        .rgba
        .chunks(4)
        .map(<[u8]>::to_vec)
        .collect();
    assert!(
        colours.len() > 2,
        "the lock screen draws its clock and prompt, not only the dim"
    );
    assert!(
        publisher(&session, "overview").is_none(),
        "the locked session withholds the desktop's actions"
    );
    // What the screen shows is the session's own resource: the same reading any app of the session
    // reads.
    let reading = session.read(LOCK).expect("the session publishes the lock");
    assert_eq!(
        reading["person"],
        tilo_identity::provisioning::login_account_display_name(),
        "it says whose session this is, as their own avatar on the bar names them, never the \
         account the password is checked against"
    );
    assert_eq!(reading["unlocking"], false);
    assert!(reading["error"].is_null(), "nothing was refused yet");
    assert!(
        reading["clock"]
            .as_str()
            .is_some_and(|clock| !clock.is_empty()),
        "it shows the time: {reading}"
    );

    // A wrong password is refused, and the screen goes on showing it. The screen says it is
    // checking while the answer is on its way. The word typed shares no letters with the refusal
    // the reading carries (its `wrong_password` case), so finding it there would be a leak.
    for keycode in spelled("omega") {
        tap(&mut session, keycode);
    }
    tap(&mut session, ENTER);
    pump(&mut session, &mut [], |session, _| {
        let reading = session.read(LOCK).expect("the session publishes the lock");
        assert!(
            !reading.to_string().contains("omega"),
            "the password the person typed is in no reading the session publishes: {reading}"
        );
        reading["checking"] == true
    });
    held.answer(tilo_session::unlock::Verdict::Wrong);
    let mut leaked = false;
    pump(&mut session, &mut [], |session, _| {
        let reading = session.read(LOCK).expect("the session publishes the lock");
        leaked |= reading.to_string().contains("omega");
        reading["error"].as_str() == Some(WRONG_PASSWORD)
    });
    assert!(
        !leaked,
        "the password the person typed is in no reading the session publishes"
    );
    assert!(
        session.compositor().locked(),
        "a wrong password keeps the session locked"
    );

    // The right one unlocks it, and the shell comes back.
    type_and_enter(&mut session, "sesame");
    held.answer(tilo_session::unlock::Verdict::Unlocks);
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().locked()
    });
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().lock_drawn()
    });
    let after = until_back(&mut session, &[DISPLAY], &shots);
    let back = apart(&after[0], &shots[0]);
    let was = apart(&after[0], &locked[0]);
    assert!(
        back * 4.0 < was && back < 24.0,
        "unlocking clears the lock screen: what the display shows is {back:.0} of 255 from the \
         shots it showed before the lock, and {was:.0} from the lock screen"
    );
    assert!(
        publisher(&session, "overview").is_some(),
        "the unlocked session publishes the desktop's actions again"
    );
}

/// The refusal, the check in flight, Caps Lock and a battery about to give out are announced as
/// they take the line under the field, and the layout chip says where it leads: a screen reader
/// hears both, in the lock screen's own window.
#[test]
fn the_lock_screen_announces_what_it_says() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    // Two layouts, so the screen offers the chip that says where a press leads.
    let mut session = Session::headless(
        Options {
            user: "ada".to_owned(),
            verifier: std::sync::Arc::new(Sesame),
            collab: false,
            app_socket: AppSocket::At(home.path().join("collab.sock")),
            config: tilo_session::SessionConfig {
                keyboard_layouts: vec!["us".to_owned(), "de".to_owned()],
                ..tilo_session::SessionConfig::default()
            },
            ..Options::default()
        },
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
    )
    .expect("session");
    let _client = mapped(&mut session, "org.example.Terminal");
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });

    // The chip beside the device's words says where a press leads, as the view names it.
    let chip = lock_says(&session, "Switch to");
    assert!(
        chip.is_some(),
        "the layout chip describes where it switches: {:?}",
        lock_words(&session)
    );

    type_and_enter(&mut session, "omega");
    pump(&mut session, &mut [], |session, _| {
        lock_live(session, "Wrong password.").is_some()
    });
    assert_eq!(
        lock_live(&session, "Wrong password."),
        Some(ui::accesskit::Live::Polite),
        "the refusal is announced as it takes the line: {:?}",
        lock_words(&session)
    );
}

/// A person who mistypes tries again: once the screen has said the password was wrong, what they
/// type next reaches the session, and the right password unlocks it. On a monitor and on a phone,
/// whose prompt lays itself out apart.
#[test]
fn a_second_try_after_a_wrong_password_unlocks() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    for (width, height) in [(WIDTH, HEIGHT), (390, 844)] {
        let home = private_home();
        let mut session = lockable_session(
            &home.path().join("collab.sock"),
            &[OutputConfig::new(DISPLAY, width, height)],
            std::sync::Arc::new(Sesame),
        );
        let _client = mapped(&mut session, "org.example.Terminal");
        let shots = pictures(&mut session, &[DISPLAY]);
        invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
        pump(&mut session, &mut [], |session, _| {
            session.compositor().locked()
        });
        until_drawn(&mut session, &[DISPLAY], &shots);

        // The wrong one: the screen says so, and stands still saying it.
        type_and_enter(&mut session, "omega");
        pump(&mut session, &mut [], |session, _| {
            lock_says(session, "Wrong password.").is_some()
        });
        until_still(&mut session, DISPLAY);

        // The right one, typed into the field that said it: it reaches the session and unlocks.
        type_and_enter(&mut session, "sesame");
        let deadline = tilo_test_env::hang_deadline();
        while session.compositor().locked() {
            let reading = session.read(LOCK).expect("the session publishes the lock");
            assert!(
                Instant::now() < deadline,
                "at {width}x{height}, the second try never reached the session: the lock reads \
                 {reading}"
            );
            session.step(REFRESH).expect("a turn of the session");
        }
    }
}

/// A person who mistypes tries again at once, without waiting for the screen: what they type the
/// moment the session refuses, before the refusal is drawn and while it still moves in, reaches
/// the session as it was typed, and so does what they type while the first check runs. The
/// password that unlocks is the word typed, never a word run together with what came before.
#[test]
fn a_quick_second_try_after_a_wrong_password_unlocks() {
    const DISPLAY: &str = "HEADLESS-1";
    for (width, height) in [(WIDTH, HEIGHT), (390, 844)] {
        for during_the_check in [false, true] {
            let home = private_home();
            let heard = std::sync::Arc::new(Heard::default());
            let mut session = lockable_session(
                &home.path().join("collab.sock"),
                &[OutputConfig::new(DISPLAY, width, height)],
                std::sync::Arc::clone(&heard)
                    as std::sync::Arc<dyn tilo_session::unlock::PasswordVerifier>,
            );
            let _client = mapped(&mut session, "org.example.Terminal");
            let shots = pictures(&mut session, &[DISPLAY]);
            invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
            pump(&mut session, &mut [], |session, _| {
                session.compositor().locked()
            });
            until_drawn(&mut session, &[DISPLAY], &shots);

            heard.hold();
            type_and_enter(&mut session, "omega");
            pump(&mut session, &mut [], |session, _| {
                session.read(LOCK).expect("the session publishes the lock")["checking"] == true
            });
            if during_the_check {
                type_and_enter(&mut session, "wagon");
            }
            heard.release();
            // No frame is waited for: the next word goes in the turn the refusal is read.
            pump(&mut session, &mut [], |session, _| {
                session.read(LOCK).expect("the session publishes the lock")["error"].as_str()
                    == Some(WRONG_PASSWORD)
            });
            type_and_enter(&mut session, "sesame");
            let deadline = tilo_test_env::hang_deadline();
            while session.compositor().locked() {
                assert!(
                    Instant::now() < deadline,
                    "at {width}x{height}, typing during the check {during_the_check}, the quick \
                     second try never unlocked: the session was given {:?}",
                    heard.given()
                );
                session.step(REFRESH).expect("a turn of the session");
            }
            let given = heard.given();
            assert_eq!(
                given.first().map(String::as_str),
                Some("omega"),
                "at {width}x{height}, the first check was the first word: {given:?}"
            );
            assert_eq!(
                given.last().map(String::as_str),
                Some("sesame"),
                "at {width}x{height}, the password that unlocked is the word typed: {given:?}"
            );
            assert!(
                given
                    .iter()
                    .all(|word| ["omega", "wagon", "sesame"].contains(&word.as_str())),
                "at {width}x{height}, every password the session was given is a word as it was \
                 typed, never two run together: {given:?}"
            );
        }
    }
}

/// A locked session over `heard` , its lock screen drawn on a monitor.
fn locked_hearing(heard: &std::sync::Arc<Heard>) -> (tempfile::TempDir, Session) {
    const DISPLAY: &str = "HEADLESS-1";
    let home = private_home();
    let mut session = lockable_session(
        &home.path().join("collab.sock"),
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        std::sync::Arc::clone(heard) as std::sync::Arc<dyn tilo_session::unlock::PasswordVerifier>,
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let shots = pictures(&mut session, &[DISPLAY]);
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    until_drawn(&mut session, &[DISPLAY], &shots);
    (home, session)
}

/// A password given while another is checked waits for that check, and each gets the verdict its
/// own word earned: a right word after a wrong one unlocks, and a wrong word after a right one is
/// never checked at all. No two checks run side by side.
#[test]
fn an_attempt_given_during_a_check_waits_for_it_and_gets_its_own_verdict() {
    let _settled = tilo_ui_base::motion::testing::settled();
    for (first, then) in [("omega", "sesame"), ("sesame", "omega")] {
        let heard = std::sync::Arc::new(Heard::default());
        let (_home, mut session) = locked_hearing(&heard);
        heard.hold();
        type_and_enter(&mut session, first);
        pump(&mut session, &mut [], |session, _| {
            session.read(LOCK).expect("the session publishes the lock")["checking"] == true
        });
        type_and_enter(&mut session, then);
        left_alone(&mut session, Duration::from_millis(500));
        assert_eq!(
            heard.given(),
            [first],
            "{then} typed while {first} is checked waits for that check"
        );
        heard.release();
        pump(&mut session, &mut [], |session, _| {
            !session.compositor().locked()
        });
        let expected: &[&str] = if first == "sesame" {
            &["sesame"]
        } else {
            &["omega", "sesame"]
        };
        assert_eq!(
            heard.given(),
            expected,
            "after {first} then {then}, the session checked its own words in turn"
        );
        assert_eq!(heard.most_at_once(), 1, "no two checks ran side by side");
    }
}

/// Wrong words typed one straight after another are checked one after another: however fast they
/// come, a check waits for the verifier's answer to the one before, and none is checked beside
/// it. Of the words typed during a check only the newest is checked next, as the person typing
/// again means the later word: however many come, no more than two are checked for them.
#[test]
fn wrong_words_in_a_row_check_the_first_then_the_newest() {
    const EACH: Duration = Duration::from_millis(400);
    let _settled = tilo_ui_base::motion::testing::settled();
    let heard = std::sync::Arc::new(Heard::slow(EACH));
    let (_home, mut session) = locked_hearing(&heard);
    let started = Instant::now();
    for word in ["omega", "wagon", "manor"] {
        type_and_enter(&mut session, word);
    }
    pump(&mut session, &mut [], |session, _| {
        heard.given().len() == 2
            && session.read(LOCK).expect("the session publishes the lock")["checking"] == false
    });
    left_alone(&mut session, EACH);
    let took = started.elapsed();
    assert_eq!(
        heard.given(),
        ["omega", "manor"],
        "the first, then the newest"
    );
    assert_eq!(heard.most_at_once(), 1, "no two checks ran side by side");
    assert!(
        took >= EACH * 2,
        "two checks of {EACH:?} each took {took:?}: they ran one after another"
    );
    assert_eq!(
        session.read(LOCK).expect("the session publishes the lock")["error"].as_str(),
        Some(WRONG_PASSWORD),
        "the last word was refused"
    );
    assert!(session.compositor().locked(), "no wrong word unlocked it");
}

/// A check still running when its lock ends another way says nothing of the next lock: lifted
/// and locked again meanwhile, the session stays locked whatever the old word earned, and the new
/// lock shows neither a check nor a refusal of a word nobody typed into it.
#[test]
fn a_check_of_a_lock_that_ended_says_nothing_of_the_next() {
    let _settled = tilo_ui_base::motion::testing::settled();
    for word in ["sesame", "omega"] {
        let heard = std::sync::Arc::new(Heard::default());
        let (_home, mut session) = locked_hearing(&heard);
        heard.hold();
        type_and_enter(&mut session, word);
        pump(&mut session, &mut [], |session, _| {
            session.read(LOCK).expect("the session publishes the lock")["checking"] == true
        });
        session
            .compositor()
            .unlock()
            .expect("the lock lifts another way");
        pump(&mut session, &mut [], |session, _| {
            !session.compositor().locked()
        });
        invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
        pump(&mut session, &mut [], |session, _| {
            session.compositor().locked()
        });
        heard.release();
        left_alone(&mut session, Duration::from_millis(500));
        assert!(
            session.compositor().locked(),
            "{word}, checked for the lock before, lifts none after it"
        );
        let lock = session.read(LOCK).expect("the session publishes the lock");
        assert_eq!(
            lock["checking"], false,
            "the new lock checks nothing: {lock}"
        );
        assert!(
            lock["error"].is_null(),
            "the new lock refuses nothing typed into it: {lock}"
        );
    }
}

/// An empty try given while a password is checked (a tool asking to unlock with nothing typed)
/// does not hide the check: the screen still says it checks, and the verdict is what it says
/// next.
#[test]
fn an_empty_try_during_a_check_leaves_it_showing() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let heard = std::sync::Arc::new(Heard::default());
    let (_home, mut session) = locked_hearing(&heard);
    heard.hold();
    type_and_enter(&mut session, "omega");
    pump(&mut session, &mut [], |session, _| {
        session.read(LOCK).expect("the session publishes the lock")["checking"] == true
    });
    session
        .invoke(LOCK, "unlock", &serde_json::Map::new())
        .expect("a tool asks to unlock with nothing typed");
    left_alone(&mut session, Duration::from_millis(200));
    let lock = session.read(LOCK).expect("the session publishes the lock");
    assert_eq!(lock["checking"], true, "the check still shows: {lock}");
    heard.release();
    pump(&mut session, &mut [], |session, _| {
        session.read(LOCK).expect("the session publishes the lock")["error"].as_str()
            == Some(WRONG_PASSWORD)
    });
}

/// A password given to a session that is not locked is never checked: there is no lock for it to
/// lift, and the session goes on as it was.
#[test]
fn a_password_given_while_unlocked_is_not_checked() {
    const DISPLAY: &str = "HEADLESS-1";
    let heard = std::sync::Arc::new(Heard::default());
    let home = private_home();
    let mut session = lockable_session(
        &home.path().join("collab.sock"),
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        std::sync::Arc::clone(&heard) as std::sync::Arc<dyn tilo_session::unlock::PasswordVerifier>,
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let typed = serde_json::json!({ "password": "sesame" });
    let empty = serde_json::Map::new();
    session
        .invoke(LOCK, "type-password", typed.as_object().unwrap_or(&empty))
        .expect("a tool types a password");
    session
        .invoke(LOCK, "unlock", &empty)
        .expect("and asks to unlock");
    left_alone(&mut session, Duration::from_millis(500));
    assert!(
        heard.given().is_empty(),
        "nothing was checked: {:?}",
        heard.given()
    );
    assert!(
        !session.compositor().locked(),
        "the session goes on unlocked"
    );
}

/// Every word the lock screen publishes to assistive technology, in every window the session
/// exports: each node's name, description and value. The words the lock says are its own.
fn lock_words(session: &Session) -> Vec<String> {
    session
        .a11y_windows()
        .into_iter()
        .flat_map(|(_, _, tree)| tree.nodes.into_iter())
        .flat_map(|(_, node)| {
            [node.label(), node.description(), node.value()]
                .into_iter()
                .flatten()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// What the lock screen says of `words`, on any of a node's name, description and value.
fn lock_says(session: &Session, words: &str) -> Option<String> {
    lock_words(session)
        .into_iter()
        .find(|said| said.contains(words))
}

/// How a screen reader is told of `words`: the live politeness of the first node saying them.
fn lock_live(session: &Session, words: &str) -> Option<ui::accesskit::Live> {
    session.a11y_windows().into_iter().find_map(|(_, _, tree)| {
        tree.nodes.into_iter().find_map(|(_, node)| {
            let says = [node.label(), node.description(), node.value()]
                .into_iter()
                .flatten()
                .any(|said| said.contains(words));
            says.then(|| node.live()).flatten()
        })
    })
}

/// Where the control the lock screen labels `words` stands, from its accessibility export.
fn lock_place(session: &Session, words: &str) -> Option<(f64, f64, f64, f64)> {
    session.a11y_windows().into_iter().find_map(|(_, _, tree)| {
        tree.nodes
            .into_iter()
            .find(|(_, node)| node.label() == Some(words))
            .and_then(|(_, node)| node.bounds())
            .map(|rect| (rect.x0, rect.y0, rect.x1, rect.y1))
    })
}

/// The lock is on screen from the first frame after the session locks — the time, whose session it
/// is and the password field: a locked session never shows the person a blank screen that waits for
/// a key.
#[test]
fn the_lock_shows_its_prompt_from_the_first_frame_after_it_locks() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let mut session = lockable_session(
        &home.path().join("collab.sock"),
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        std::sync::Arc::new(Sesame),
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    session.step(REFRESH).expect("a turn of the session");
    assert!(
        session.compositor().lock_drawn(),
        "the lock is drawn on the first frame after the session locks"
    );
    let drawn: std::collections::BTreeSet<Vec<u8>> = session
        .compositor()
        .screenshot(DISPLAY)
        .expect("screenshot")
        .rgba
        .chunks(4)
        .map(<[u8]>::to_vec)
        .collect();
    assert!(
        drawn.len() > 2,
        "the first frame shows the clock, the person and the prompt, not only the dim"
    );
    let reading = session.read(LOCK).expect("the session publishes the lock");
    assert_eq!(
        reading["person"],
        tilo_identity::provisioning::login_account_display_name(),
        "the first frame names the person whose session it is"
    );
}

/// The colours `frame` is drawn in.
fn colours(frame: &image::RgbaImage) -> std::collections::BTreeSet<[u8; 4]> {
    frame.pixels().map(|pixel| pixel.0).collect()
}

/// The displays as the test control's snapshot draws them: the PNG the session writes under `home` for
/// `name` , read back.
#[track_caller]
fn control_picture(
    session: &mut Session,
    control: &Path,
    home: &Path,
    name: &str,
) -> image::RgbaImage {
    let path = home.join(format!("{name}.png"));
    let asked = crate::common::control(
        session,
        control,
        &serde_json::json!({
            "op": "snapshot",
            "path": path.to_str().expect("a path the socket carries"),
        }),
    );
    assert_eq!(
        asked["ok"]["frame"], 0,
        "the test control draws {name}: {asked}"
    );
    image::open(&path)
        .unwrap_or_else(|error| panic!("{name}: {error}"))
        .to_rgba8()
}

/// The colours the session's own look at `display` shows now: the displays as the person in front
/// of them sees them, nothing withheld. A locked session takes no picture through its development
/// socket, so a check of the lock screen reads it here, the way a locked session allows.
#[track_caller]
fn shown_colours(session: &mut Session, display: &str) -> std::collections::BTreeSet<[u8; 4]> {
    session
        .compositor()
        .read_back_shown(&tilo_compositor::capture::Target::output(display))
        .expect("the session's own look at the display")
        .rgba
        .chunks_exact(4)
        .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
        .collect()
}

/// The lock the session holds is what the displays show, and a check reads it the way a locked
/// session allows: the session's own look at its displays draws the lock screen, while a copy that
/// leaves the session is the one placeholder and the development socket takes no picture at all.
/// Unlocking puts the shell back in both, and the socket draws again.
#[test]
fn a_check_reads_the_lock_screen_the_displays_show_and_unlocking_puts_the_shell_back() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let control = home.path().join("test-control.sock");
    let mut session = Session::headless(
        Options {
            app_socket: AppSocket::At(home.path().join("collab.sock")),
            test_control: Some(control.clone()),
            ..locking_options(std::sync::Arc::new(Sesame))
        },
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
    )
    .expect("session");
    session.step(Duration::from_millis(1)).expect("a turn");

    // The shell, as the test control draws it before anything locks.
    let shots = control_picture(&mut session, &control, home.path(), "shots");
    assert!(colours(&shots).len() > 8, "the shots, not a flat frame");

    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().lock_drawn()
    });
    // The screen arrives on its own motion: what a person sees is the frame it settles at, not the
    // first one the app drew on its way in.
    until_still(&mut session, DISPLAY);
    assert!(
        session.compositor().lock_drawn(),
        "the session locked with its lock screen"
    );

    // The lock screen is on the display: more than a placeholder's one colour, and not the
    // placeholder a copy gets. A locked session takes no picture through its development socket,
    // so a check reads the display the way a locked session allows: the session's own look at it,
    // the lock screen it shows and nothing behind it.
    let refused = crate::common::control(
        &mut session,
        &control,
        &serde_json::json!({
            "op": "snapshot",
            "path": home.path().join("refused.png").to_str().expect("a path the socket carries"),
        }),
    );
    assert_eq!(
        refused["error"]["code"], "session_locked",
        "a locked session takes no picture through its development socket: {refused}"
    );
    assert!(
        !home.path().join("refused.png").exists(),
        "nothing was written for the refused picture"
    );
    let locked = shown_colours(&mut session, DISPLAY);
    assert!(
        locked.len() > 8,
        "the lock screen is on the display: {} colours in it",
        locked.len()
    );
    assert_ne!(
        locked,
        colours(&shots),
        "the display shows the lock screen, not the shots it covered"
    );
    let copy: std::collections::BTreeSet<[u8; 4]> = session
        .compositor()
        .read_back_region(DISPLAY, (0, 0, WIDTH, HEIGHT))
        .expect("a copy of the display")
        .rgba
        .chunks_exact(4)
        .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
        .collect();
    assert_eq!(copy.len(), 1, "a copy withholds the lock screen: {copy:?}");
    assert_ne!(
        locked, copy,
        "the session's own look draws the lock screen, not the copy's placeholder"
    );

    // The right password unlocks it, and the shell comes back to the test control and to a copy of the
    // display alike.
    type_and_enter(&mut session, "sesame");
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().locked()
    });
    let back = control_picture(&mut session, &control, home.path(), "shots-again");
    assert!(
        colours(&back).len() > 8,
        "the shots is back on the display, not the lock screen"
    );
    let copy: std::collections::BTreeSet<[u8; 4]> = session
        .compositor()
        .read_back_region(DISPLAY, (0, 0, WIDTH, HEIGHT))
        .expect("a copy of the display")
        .rgba
        .chunks_exact(4)
        .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
        .collect();
    assert!(copy.len() > 8, "a copy is the shots again");
}

/// A session on two displays, the second smaller than the first: the lock screen covers every one
/// of them while the session is locked, its prompt on the display the person works on and its
/// artwork alone on the other, and a press on either of them reaches it. A password unlocks both.
#[test]
fn every_display_shows_the_lock_screen_while_the_session_is_locked() {
    const DISPLAYS: [&str; 2] = ["HEADLESS-1", "HEADLESS-2"];
    let _settled = tilo_ui_base::motion::testing::settled();
    // What the shell shows before the lock and after it is the same shell: the bar's own minute
    // turning over in between is not a difference.
    let _clock = tilo_test_env::held_wall_clock();
    let external = OutputConfig::new("HEADLESS-2", 1024, 768).at(WIDTH, 0);
    let home = private_home();
    let mut session = lockable_session(
        &home.path().join("collab.sock"),
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT), external],
        std::sync::Arc::new(Sesame),
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let shots = pictures(&mut session, &DISPLAYS);

    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    let locked = until_drawn(&mut session, &DISPLAYS, &shots);
    // The prompt stands once, on the display in use (the first, as nothing moved focus off it);
    // the other display shows the artwork without it.
    let shown = apart(&locked[0], &locked[1]);
    assert!(
        shown > CLOSE,
        "the prompt stands on one display only, but both pictures are within {shown:.0} of 255"
    );

    // A press on the display without the prompt brings up the screen's own keyboard by the
    // prompt: the screen is what the person touches, on whichever display they touch.
    session
        .compositor()
        .input(InputEvent::PointerMotion {
            x: f64::from(WIDTH) + 500.0,
            y: 300.0,
        })
        .expect("motion");
    session
        .compositor()
        .input(InputEvent::PointerButton {
            button: 0x110,
            pressed: true,
        })
        .expect("press");
    session
        .compositor()
        .input(InputEvent::PointerButton {
            button: 0x110,
            pressed: false,
        })
        .expect("release");
    // The keyboard comes up by the prompt, on the display in use.
    until_drawn(&mut session, &DISPLAYS[..1], &locked[..1]);

    type_and_enter(&mut session, "sesame");
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().locked()
    });
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().lock_drawn()
    });
    until_back(&mut session, &DISPLAYS, &shots);
}

/// The lock the power menu offers is the session's own: choosing it puts the lock screen up, as the
/// session's own action does.
#[test]
fn the_power_menus_lock_puts_the_lock_screen_up() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let mut session = lockable_session(
        &home.path().join("collab.sock"),
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
        std::sync::Arc::new(Sesame),
    );
    session.step(Duration::from_millis(1)).expect("step");
    session
        .invoke(
            tilo_session::SESSION_RESOURCE,
            "power-menu",
            &serde_json::Map::new(),
        )
        .expect("the power menu opens");
    session.step(Duration::from_millis(1)).expect("step");
    let menu = session
        .read(tilo_session::shell::state::POWER_MENU)
        .expect("the power menu is published");
    let offers = menu["offers"].as_array().expect("its choices").clone();
    assert!(
        offers.iter().any(|offer| offer == "lock"),
        "a session a password unlocks offers locking: {offers:?}"
    );
    session
        .invoke(
            tilo_session::shell::state::POWER_MENU,
            "power-lock",
            &serde_json::Map::new(),
        )
        .expect("lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    assert!(
        session.compositor().lock_drawn(),
        "the session locked with its lock screen"
    );
}

/// What plays reaches the screen in its reading, and the transport the screen
/// offers steers the player the session hosts: the locked screen's transport,
/// as the unlocked one's.
#[test]
fn the_lock_screens_transport_steers_whatever_plays() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let asked = Rc::new(RefCell::new(Vec::new()));
    let published = Publishing::default();
    let mut session = crate::common::headless(Options {
        services: vec![Box::new(PlayerService::new(
            Rc::clone(&asked),
            published.clone(),
        ))],
        user: "ada".to_owned(),
        verifier: std::sync::Arc::new(Sesame),
        collab: false,
        app_socket: AppSocket::At(home.path().join("collab.sock")),
        ..Options::default()
    });
    // The services publish what plays and what the pack holds; the session reads both, and the
    // screen shows what it read.
    published.set_playing(Some(song("Clair de lune", "Claude Debussy", true, true)));
    published.set_battery(62, true);
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    pump(&mut session, &mut [], |session, _| {
        session.read(LOCK).is_some_and(|reading| {
            reading["media"]["title"] == "Clair de lune"
                // What the device says about itself reaches the screen too.
                && reading["status"]["battery"]["percent"] == 62
                && reading["status"]["battery"]["charging"] == true
        })
    });

    for action in ["play-pause", "next-track"] {
        invoke(&mut session, LOCK, action);
    }
    pump(&mut session, &mut [], |_, _| asked.borrow().len() == 2);
    assert_eq!(
        *asked.borrow(),
        ["play-pause", "next"],
        "the locked screen's transport reaches the player, as the unlocked one does"
    );

    // With nothing playing there is no transport, and no player is steered.
    published.set_playing(None);
    for _ in 0..20 {
        session.step(Duration::from_millis(1)).expect("step");
    }
    invoke(&mut session, LOCK, "play-pause");
    for _ in 0..20 {
        session.step(Duration::from_millis(1)).expect("step");
    }
    assert_eq!(
        *asked.borrow(),
        ["play-pause", "next"],
        "nothing plays, so nothing is asked of a player"
    );
}

/// What the services publish, as the test changes it: the players' state and the pack's charge.
#[derive(Clone, Default)]
pub(super) struct Publishing {
    /// What plays, as the audio service reports it: the players, and nothing while nothing plays.
    playing: Rc<RefCell<Option<serde_json::Value>>>,
    /// The charge of the pack this machine runs on, as the power service reports it; `None` while
    /// it has not read one.
    battery: Rc<RefCell<Option<serde_json::Value>>>,
    /// Whether what it publishes moved since the session last read it.
    moved: Rc<Cell<bool>>,
}

impl Publishing {
    /// Publish `playing` as what plays.
    pub(super) fn set_playing(&self, playing: Option<serde_json::Value>) {
        *self.playing.borrow_mut() = playing;
        self.moved.set(true);
    }

    /// Publish the charge the pack reports.
    fn set_battery(&self, percent: u8, charging: bool) {
        *self.battery.borrow_mut() = Some(serde_json::json!({
            "present": true,
            "percentage": percent,
            "state": if charging { "charging" } else { "discharging" },
            "on_battery": !charging,
        }));
        self.moved.set(true);
    }
}

/// The player, as a system service the session hosts: it publishes what plays and what the pack
/// holds, and records what it was asked.
pub(super) struct PlayerService {
    asked: Rc<RefCell<Vec<String>>>,
    published: Publishing,
}

impl PlayerService {
    /// A player that publishes nothing until the test hands it what plays.
    pub(super) fn new(asked: Rc<RefCell<Vec<String>>>, published: Publishing) -> Self {
        Self { asked, published }
    }
}

impl tilo_session::Service for PlayerService {
    fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
        let spec = |id: &'static str| {
            tilo_actions::ActionSpec::typed_operation(
                id,
                id,
                String::new(),
                tilo_actions::OperationKind::Effect,
                "test.player",
                Vec::new(),
                move |_| tilo_actions::EncodedAction::encode_operation("test.player", &id).unwrap(),
            )
        };
        vec![
            tilo_actions::ResourceSpec::new(tilo_session::MEDIA, "media", "Player")
                .with_action(spec("play-pause"))
                .with_action(spec("next"))
                .with_action(spec("previous")),
            tilo_actions::ResourceSpec::new(
                tilo_session_power::BATTERY,
                "power:battery",
                "Battery",
            ),
        ]
    }

    fn read(&self, resource: &str) -> Option<serde_json::Value> {
        match resource {
            tilo_session::MEDIA => self.published.playing.borrow().clone(),
            tilo_session_power::BATTERY => self.published.battery.borrow().clone(),
            _ => None,
        }
    }

    fn poll(&mut self) -> bool {
        self.published.moved.replace(false)
    }

    fn invoke(
        &mut self,
        _resource: &str,
        action: &str,
        _arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
        self.asked.borrow_mut().push(action.to_owned());
        Ok(tilo_service::Started::Done(
            tilo_actions::ActionOutput::default(),
        ))
    }
}

/// A song the player plays, as the audio service publishes it: what the lock screen names on
/// its card, and what it offers to do with it.
fn song(title: &str, subtitle: &str, playing: bool, controls: bool) -> serde_json::Value {
    serde_json::json!({
        "players": [{
            "identity": "Music",
            "title": title,
            "artist": subtitle,
            "playing": playing,
            "paused": !playing,
            "can-play": controls,
            "can-pause": controls,
            "can-previous": controls,
            "can-next": controls,
        }]
    })
}

/// How far a pixel's colour has to move for the screen to have drawn something there, rather than
/// the same shape edge antialiased again.
const DIFFERS: u8 = 24;

/// How long a screen draws the same frame before what it drew is what it settled at: an appearance,
/// a layout and a fade take frames to finish, and a busy machine may draw none of them for a while.
const STILL_FOR: Duration = Duration::from_secs(1);

/// The width the lock screen draws its card at, in logical pixels: the box it lays out what it
/// shows of the session in.
const CARD: u32 = 400;

/// The pixels of `now` that differ from `was` by more than [`DIFFERS`]: their bounding box and how
/// many there are, `None` when the two frames show the same screen.
fn redrawn(
    now: &tilo_compositor::Screenshot,
    was: &tilo_compositor::Screenshot,
) -> Option<((u32, u32, u32, u32), u32)> {
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    let mut count = 0;
    let width = now.width.min(was.width);
    for y in 0..now.height.min(was.height) {
        // A row the two frames hold byte for byte moved nowhere, and of two frames of a screen at
        // rest that is every row: only a row that differs is read a pixel at a time.
        if let (Some(here), Some(there)) = (row_of(now, y, width), row_of(was, y, width))
            && here == there
        {
            continue;
        }
        for x in 0..width {
            let (Some(here), Some(there)) = (now.pixel(x, y), was.pixel(x, y)) else {
                continue;
            };
            let moved = here
                .iter()
                .zip(there.iter())
                .map(|(here, there)| here.abs_diff(*there))
                .max()
                .unwrap_or(0);
            if moved <= DIFFERS {
                continue;
            }
            count += 1;
            bounds = Some(match bounds {
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                None => (x, y, x, y),
            });
        }
    }
    bounds.map(|bounds| (bounds, count))
}

/// The first `width` pixels of row `y` of `shot` as its bytes, when the frame holds them all.
fn row_of(shot: &tilo_compositor::Screenshot, y: u32, width: u32) -> Option<&[u8]> {
    let start = (y as usize)
        .checked_mul(shot.width as usize)?
        .checked_mul(4)?;
    let end = start.checked_add((width as usize).checked_mul(4)?)?;
    shot.rgba.get(start..end)
}

/// Step the session until `display` has drawn the same frame for a while, and return it: what the
/// screen settled at.
/// A screen paints in stages, and a locked output shows the frame it has until the next arrives:
/// what a screen drew of a reading is the frame it stops changing at, not the first one that
/// differs.
#[track_caller]
fn until_still(session: &mut Session, display: &str) -> tilo_compositor::Screenshot {
    let deadline = tilo_test_env::hang_deadline();
    let mut waking = Waking::new();
    let mut last = session
        .compositor()
        .screenshot(display)
        .expect("screenshot");
    let mut since = Instant::now();
    loop {
        waking.keep(session);
        session.step(REFRESH).expect("a turn of the session");
        let now = session
            .compositor()
            .screenshot(display)
            .expect("screenshot");
        if redrawn(&now, &last).is_some() {
            since = Instant::now();
        } else if since.elapsed() >= STILL_FOR {
            return now;
        }
        assert!(
            Instant::now() < deadline,
            "the lock screen never stopped changing what it draws"
        );
        last = now;
    }
}

/// Step the session until `display` draws something other than `was` and returns the frame it
/// settles at: the lock screen's answer to a reading.
/// The screen lays out and paints a reading over the frames that follow it, so a frame that differs
/// from `was` is not yet what it drew of it.
#[track_caller]
fn until_redrawn(
    session: &mut Session,
    display: &str,
    was: &tilo_compositor::Screenshot,
) -> tilo_compositor::Screenshot {
    let deadline = tilo_test_env::hang_deadline();
    let mut waking = Waking::new();
    let mut last = was.clone();
    let mut since = Instant::now();
    loop {
        waking.keep(session);
        let now = session
            .compositor()
            .screenshot(display)
            .expect("screenshot");
        if redrawn(&now, was).is_some() {
            if redrawn(&now, &last).is_some() {
                since = Instant::now();
            } else if since.elapsed() >= STILL_FOR {
                return now;
            }
        } else {
            since = Instant::now();
        }
        assert!(
            Instant::now() < deadline,
            "the lock screen drew nothing new for the reading the session published"
        );
        last = now;
        session.step(REFRESH).expect("a turn of the session");
    }
}

/// Step the session until the lock's reading says `media` , which is what the session publishes for
/// the screen: the reading any app of it reads.
#[track_caller]
fn until_media(session: &mut Session, media: impl Fn(&serde_json::Value) -> bool) {
    let deadline = tilo_test_env::hang_deadline();
    let mut waking = Waking::new();
    loop {
        if session
            .read(LOCK)
            .is_some_and(|reading| media(&reading["media"]))
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the session published no such reading of what plays"
        );
        waking.keep(session);
        session.step(REFRESH).expect("a turn of the session");
    }
}

/// The display the lock screen shows on.
const DISPLAY: &str = "HEADLESS-1";

/// A locked session, with a player the session hosts: what it
/// publishes of what plays, and what the player was asked.
pub(super) struct Locked {
    /// The window on the shell the lock came over, which keeps the session's compositor showing a
    /// shell under it.
    _client: TestClient,
    pub(super) session: Session,
    asked: Rc<RefCell<Vec<String>>>,
    /// What the player publishes, which the session shows on the lock.
    published: Publishing,
    /// What the screen drew with nothing playing.
    pub(super) quiet: tilo_compositor::Screenshot,
    _home: tempfile::TempDir,
}

impl Locked {
    /// Lock a session and read the screen it drew with nothing playing.
    pub(super) fn new() -> Self {
        Self::themed(ui::headless::fixture_runner_inputs)
    }

    /// The same, drawn by a shell presenting itself through `presentation` .
    pub(super) fn themed(presentation: fn() -> ui::application::ComponentRunnerInputs) -> Self {
        let home = private_home();
        let asked = Rc::new(RefCell::new(Vec::new()));
        let published = Publishing::default();
        let mut session = Session::headless(
            Options {
                presentation,
                services: vec![Box::new(PlayerService::new(
                    Rc::clone(&asked),
                    published.clone(),
                ))],
                user: "ada".to_owned(),
                verifier: std::sync::Arc::new(Sesame),
                collab: false,
                app_socket: AppSocket::At(home.path().join("collab.sock")),
                ..Options::default()
            },
            &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        )
        .expect("session");
        let client = mapped(&mut session, "org.example.Terminal");
        let shots = pictures(&mut session, &[DISPLAY]);
        invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
        pump(&mut session, &mut [], |session, _| {
            session.compositor().locked()
        });
        until_drawn(&mut session, &[DISPLAY], &shots);
        let quiet = until_still(&mut session, DISPLAY);
        Self {
            _client: client,
            session,
            asked,
            published,
            quiet,
            _home: home,
        }
    }

    /// Play `now` in the player the session follows and read the screen the app drew in answer to
    /// what it drew in `was` : the session says what plays in its reading, and the app draws that
    /// reading.
    #[track_caller]
    pub(super) fn plays(
        &mut self,
        now: Option<serde_json::Value>,
        media: impl Fn(&serde_json::Value) -> bool,
        was: &tilo_compositor::Screenshot,
    ) -> tilo_compositor::Screenshot {
        self.published.set_playing(now);
        until_media(&mut self.session, media);
        until_redrawn(&mut self.session, DISPLAY, was)
    }
}

/// What plays reaches the lock screen, and the transport it draws steers the player the session
/// hosts.
///
/// What the screen draws is read from its frame: each change of the reading the session publishes
/// changes the card it drew, and the card goes when nothing plays.
#[test]
fn the_lock_screen_draws_what_plays_and_its_transport_steers_the_player() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The session publishes the time it is to the minute and the screen draws it: held at the
    // minute the test runs in, the screen changes for what plays and for nothing else.
    let at = tilo_process_services::time::wall()
        .checked_sub(Duration::from_secs(
            u64::try_from(
                tilo_ui_base::clock::local_now()
                    .timestamp()
                    .as_second()
                    .rem_euclid(60),
            )
            .expect("a second of the minute"),
        ))
        .expect("the minute the test runs in");
    tilo_process_services::time::testing::with_wall(at, || {
        let mut locked = Locked::new();
        let quiet = locked.quiet.clone();

        // A track starts playing: the session publishes it with the lock, and the app draws the
        // card it was given, under the clock and the field, no wider than the card the screen has.
        let playing = locked.plays(
            Some(song("Clair de lune", "Claude Debussy", true, true)),
            |media| {
                media["title"] == "Clair de lune"
                    && media["playing"] == true
                    && media["can_toggle"] == true
                    && media["can_next"] == true
                    && media["can_previous"] == true
            },
            &quiet,
        );
        let ((x0, _, x1, _), drawn) = redrawn(&playing, &quiet).expect("the app drew what plays");
        assert!(
            drawn > 500,
            "the lock screen drew the song, and not {drawn} pixels of it"
        );
        assert!(
            x1 - x0 <= CARD + 40,
            "the app drew the card of what plays, {} wide, and the ground around it",
            x1 - x0
        );
        assert!(
            u32::abs_diff(x0 + x1, u32::try_from(WIDTH).unwrap()) <= 80,
            "the card is centred on the screen the session shows it on: {x0}..{x1}"
        );
        assert!(
            quiet.pixel(2, 2) == playing.pixel(2, 2),
            "the app drew the card on the ground it stands on, rather than repainting that ground"
        );

        // The transport the screen draws asks the player the session hosts for the song it shows,
        // pressed as the person presses it.
        for control in ["Pause", "Next track"] {
            crate::common::press_control(&mut locked.session, control);
        }
        pump(&mut locked.session, &mut [], |_, _| {
            locked.asked.borrow().len() == 2
        });
        assert_eq!(
            *locked.asked.borrow(),
            ["play-pause", "next"],
            "the transport the lock screen draws reaches the player the session hosts"
        );

        // Only the title changes: the screen draws the song its reading names.
        let retitled = locked.plays(
            Some(song("Nocturne", "Claude Debussy", true, true)),
            |media| media["title"] == "Nocturne",
            &playing,
        );

        // Only who it is by changes: the line under it is drawn too.
        let credited = locked.plays(
            Some(song("Nocturne", "Frédéric Chopin", true, true)),
            |media| media["subtitle"] == "Frédéric Chopin",
            &retitled,
        );

        // What the player can be asked changes: the screen draws the transport it is told of, and
        // none where the player offers none.
        let stilled = locked.plays(
            Some(song("Nocturne", "Frédéric Chopin", false, false)),
            |media| {
                media["playing"] == false
                    && media["can_toggle"] == false
                    && media["can_next"] == false
            },
            &credited,
        );

        // Nothing plays: the card goes.
        locked.plays(None, serde_json::Value::is_null, &stilled);
    });
}

/// How far apart two pictures of a screen are, of 255: the most one cell of the grid they are
/// compared on differs by.
pub(super) fn apart(one: &[f64], other: &[f64]) -> f64 {
    one.iter()
        .zip(other)
        .map(|(here, there)| (here - there).abs())
        .fold(0.0_f64, f64::max)
}

/// How much two pictures of the same screen may differ and still be the same screen: the grid's
/// cells may be resampled differently on displays of different sizes.
pub(super) const CLOSE: f64 = 6.0;

/// What a screenshot shows, as the mean brightness of each cell of a grid laid over it: a screen
/// filling two displays of different sizes fills the same part of each.
pub(super) fn picture(shot: &tilo_compositor::Screenshot) -> Vec<f64> {
    const COLUMNS: u32 = 16;
    const ROWS: u32 = 10;
    let mut cells = Vec::with_capacity((COLUMNS * ROWS) as usize);
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let left = column * shot.width / COLUMNS;
            let right = (column + 1) * shot.width / COLUMNS;
            let top = row * shot.height / ROWS;
            let bottom = (row + 1) * shot.height / ROWS;
            // Summed as whole numbers over each row's own bytes: a cell holds at most a few
            // million of them, which a float holds exactly, so the mean is the one a sum of floats
            // gives.
            let mut sum = 0_u64;
            let mut channels = 0_u64;
            for y in top..bottom {
                let bytes = row_of(shot, y, right).expect("inside the image");
                let mut at = left as usize * 4;
                while at < bytes.len() {
                    sum +=
                        u64::from(bytes[at]) + u64::from(bytes[at + 1]) + u64::from(bytes[at + 2]);
                    channels += 3;
                    at += 4;
                }
            }
            cells.push(sum as f64 / channels as f64);
        }
    }
    cells
}

/// The box every pixel `after` changed from `before` covers, `None` when the two pictures are the
/// same.
pub(super) fn changed(
    before: &tilo_compositor::Screenshot,
    after: &tilo_compositor::Screenshot,
) -> Option<(usize, usize, usize, usize)> {
    let (width, height) = (after.width as usize, after.height as usize);
    let mut box_of: Option<(usize, usize, usize, usize)> = None;
    for y in 0..height {
        // A row the two pictures hold byte for byte changed nowhere.
        let bytes = y * width * 4..(y + 1) * width * 4;
        if before.rgba[bytes.clone()] == after.rgba[bytes] {
            continue;
        }
        for x in 0..width {
            let at = (y * width + x) * 4;
            if before.rgba[at..at + 4] == after.rgba[at..at + 4] {
                continue;
            }
            box_of = Some(match box_of {
                None => (x, y, x + 1, y + 1),
                Some((left, top, right, bottom)) => {
                    (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1))
                }
            });
        }
    }
    box_of
}

/// A level key pressed on the lock screen is answered there: the readout shows over the lock, on
/// the display the person is at, and the lock keeps every key and pointer press it always did.
#[test]
fn a_level_key_pressed_on_the_lock_screen_answers_over_it() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    // The screen's clock is the machine's, and it turns over when it does: held, the pictures
    // either side of the key show the same minute, and what changed between them is what the key
    // drew.
    let _clock = tilo_test_env::held_wall_clock();
    let home = private_home();
    let held = std::sync::Arc::new(Held::new());
    let asked = Rc::new(RefCell::new(Vec::new()));
    let mut session = crate::common::headless_on(
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        Options {
            user: "ada".to_owned(),
            verifier: std::sync::Arc::clone(&held)
                as std::sync::Arc<dyn tilo_session::unlock::PasswordVerifier>,
            collab: false,
            app_socket: AppSocket::At(home.path().join("collab.sock")),
            services: vec![Box::new(Audio::speakers(Rc::clone(&asked)))],
            ..Options::default()
        },
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    // What the desktop offers and draws before the lock comes over it, kept to prove that none
    // of it is offered or drawn once it is: the shell's own words, and the window's pixels.
    pump(&mut session, &mut [], |session, _| {
        session
            .accessible_labels()
            .iter()
            .any(|label| label == "Launcher")
    });
    let desktop = session.accessible_labels();
    assert!(
        desktop.iter().any(|label| label == "Launcher"),
        "the desktop is offered while it shows: {desktop:?}"
    );
    let showing = session
        .compositor()
        .screenshot(DISPLAY)
        .expect("screenshot");
    assert!(
        showing
            .rgba
            .chunks_exact(4)
            .any(|pixel| pixel[..3] == [200, 40, 40]),
        "the window behind the lock is drawn while the desktop shows"
    );
    let shots = pictures(&mut session, &[DISPLAY]);
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    let locked = until_drawn(&mut session, &[DISPLAY], &shots);
    let before = session
        .compositor()
        .screenshot(DISPLAY)
        .expect("screenshot");
    assert!(
        apart(&picture(&before), &locked[0]) < CLOSE,
        "the locked screen is still the one drawn under the key"
    );
    // Nothing of the desktop is offered or drawn while it is locked: the shell's words are
    // withheld, and the window behind the lock is not one pixel of what the screen shows.
    let offered = session.accessible_labels();
    assert!(
        !offered.iter().any(|label| label == "Launcher"),
        "no part of the desktop is offered while it is locked: {offered:?}"
    );
    assert!(
        !before
            .rgba
            .chunks_exact(4)
            .any(|pixel| pixel[..3] == [200, 40, 40]),
        "no window behind the lock is drawn over it"
    );

    // The sound key works here: it changes a level and reveals nothing behind
    // the lock. Its readout answers on the screen the key was pressed at.
    //
    // The readout stands for a moment of its own, and a machine running the
    // whole suite can spend that moment on the turn that raised it: the key,
    // the words it answers with and the frame that draws them are read at one
    // reading of the clock, so the frame measured is the one the key drew.
    let after = tilo_process_services::time::testing::with_monotonic_time(
        tilo_process_services::time::now(),
        || {
            tap(&mut session, keys::VOLUME_UP);
            assert_eq!(
                readout_saying(&mut session, "Speakers, Muted"),
                "Speakers, Muted",
                "the locked session answers the device key, naming the output"
            );
            assert_eq!(
                session
                    .accessible_labels()
                    .iter()
                    .filter(|label| *label == "Speakers, Muted")
                    .count(),
                1,
                "the readout is offered once, over the lock, and the shell behind it stays unread"
            );
            // The frame the answer is drawn in, over the lock's own: step until a frame differs from
            // the lock's and the next one is the same, so what is measured is the readout at rest
            // rather than a frame of its arrival.
            let mut last: Option<tilo_compositor::Screenshot> = None;
            pump(&mut session, &mut [], |session, _| {
                let now = session
                    .compositor()
                    .screenshot(DISPLAY)
                    .expect("screenshot");
                let drawn = changed(&before, &now).is_some();
                let settled = last.as_ref().is_some_and(|last| last.rgba == now.rgba);
                last = Some(now);
                drawn && settled
            });
            last.expect("the readout's frame")
        },
    );
    assert!(
        !asked.borrow().is_empty(),
        "the key reached the sound service while locked"
    );
    // The lock's own frame stays: what changed is the readout drawn over it,
    // across the middle of the display's foot.
    let (left, top, right, bottom) =
        changed(&before, &after).expect("the readout paints over the lock");
    // The readout stands on the middle of the screen, as one band: its frame is what the system
    // settings draw, so what is held is that it is centred and of the readout's size, never the
    // width of a frame of its arrival.
    assert!(
        left.midpoint(right).abs_diff(WIDTH as usize / 2) <= 24 && right - left <= 500,
        "the readout is across the middle of the screen: {left}..{right}"
    );
    assert!(
        (640..=760).contains(&top) && (640..=800).contains(&bottom),
        "the readout is on the screen's foot, over the lock: {top}..{bottom}"
    );
}

/// How long the lock screen is left alone to go quiet: past the twenty seconds it waits for input,
/// and past the fade that follows.
pub(super) const GONE_QUIET: Duration = Duration::from_secs(23);

/// Step the session for `span` of the clock with nobody touching it: what a person who walked away
/// leaves the lock screen to.
pub(super) fn left_alone(session: &mut Session, span: Duration) {
    let until = Instant::now() + span;
    while Instant::now() < until {
        session.step(REFRESH).expect("a turn of the session");
    }
}

/// The screen locks while the person is typing: what they type as it comes up lands on the lock,
/// whatever shows it, and the lock still takes their password after it has gone quiet. No timing of
/// a key against the lock leaves the person with a screen nothing they press reaches.
#[test]
fn a_lock_that_came_up_while_the_person_typed_takes_their_password_after_it_went_quiet() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let mut session = lockable_session(
        &home.path().join("collab.sock"),
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        std::sync::Arc::new(Sesame),
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let shots = pictures(&mut session, &[DISPLAY]);
    // Typing into the terminal, and the screen locks under the keys.
    type_word(&mut session, "ms");
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    type_and_enter(&mut session, "wrong");
    pump(&mut session, &mut [], |session, _| {
        let reading = session.read(LOCK).expect("the session publishes the lock");
        reading["error"].as_str() == Some(WRONG_PASSWORD)
    });
    until_drawn(&mut session, &[DISPLAY], &shots);

    // The person went away, and the screen went quiet.
    left_alone(&mut session, GONE_QUIET);

    // They come back and type their password: it unlocks.
    type_and_enter(&mut session, "sesame");
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().locked()
    });
}

/// A pointer event, as the person's mouse sends it, and a turn of the session after it.
fn pointer(session: &mut Session, event: InputEvent) {
    session
        .compositor()
        .input(event)
        .expect("the pointer's event");
    session
        .step(Duration::from_millis(1))
        .expect("a turn of the session");
}

/// The left button.
const LEFT: u32 = 0x110;

/// A window that opens behind the lock, or asks for the keyboard there, never takes it from the
/// lock: the password the person types still reaches what unlocks.
#[test]
fn a_window_that_opens_behind_the_lock_leaves_the_keyboard_to_it() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let mut session = lockable_session(
        &home.path().join("collab.sock"),
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        std::sync::Arc::new(Sesame),
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let shots = pictures(&mut session, &[DISPLAY]);
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    until_drawn(&mut session, &[DISPLAY], &shots);

    // An app opens a window while the screen is locked.
    let _late = mapped(&mut session, "org.example.Editor");
    left_alone(&mut session, Duration::from_millis(200));

    type_and_enter(&mut session, "sesame");
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().locked()
    });
}

/// The screen locks while the pointer moves, and while a button is held in a drag: the pointer's
/// events go on arriving through the lock, and a click and the password still unlock it.
#[test]
fn a_lock_that_came_up_under_a_moving_pointer_and_a_drag_still_unlocks() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = private_home();
    let mut session = lockable_session(
        &home.path().join("collab.sock"),
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        std::sync::Arc::new(Sesame),
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let shots = pictures(&mut session, &[DISPLAY]);
    // A drag under way over the window, the pointer still moving as the screen locks.
    pointer(
        &mut session,
        InputEvent::PointerMotion { x: 300.0, y: 300.0 },
    );
    pointer(
        &mut session,
        InputEvent::PointerButton {
            button: LEFT,
            pressed: true,
        },
    );
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    for step in 0..20_u32 {
        let x = 300.0 + f64::from(step) * 10.0;
        pointer(&mut session, InputEvent::PointerMotion { x, y: 320.0 });
    }
    pointer(
        &mut session,
        InputEvent::PointerButton {
            button: LEFT,
            pressed: false,
        },
    );
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    until_drawn(&mut session, &[DISPLAY], &shots);

    // A click on the lock, as a person does to find the field, then the password.
    let middle = (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0);
    pointer(
        &mut session,
        InputEvent::PointerMotion {
            x: middle.0,
            y: middle.1,
        },
    );
    for pressed in [true, false] {
        pointer(
            &mut session,
            InputEvent::PointerButton {
                button: LEFT,
                pressed,
            },
        );
    }
    type_and_enter(&mut session, "sesame");
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().locked()
    });
}

/// A finger reaches the lock screen, which stands over everything while it
/// shows, as a click does: a press on its ground brings up the keyboard it draws for a finger.
#[test]
fn a_finger_on_the_lock_brings_up_its_keyboard() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = tilo_test_env::held_wall_clock();
    let home = private_home();
    let mut session = crate::common::headless_on(
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        Options {
            user: "ada".to_owned(),
            verifier: std::sync::Arc::new(Sesame),
            collab: false,
            app_socket: AppSocket::At(home.path().join("collab.sock")),
            ..Options::default()
        },
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let shots = pictures(&mut session, &[DISPLAY]);
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    until_drawn(&mut session, &[DISPLAY], &shots);
    let before = pictures(&mut session, &[DISPLAY]);

    // A finger on the screen's ground, above the prompt.
    let ground = (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 8.0);
    super::keyboard::finger(&mut session, ground);
    left_alone(&mut session, Duration::from_millis(300));
    let after = pictures(&mut session, &[DISPLAY]);
    assert!(
        apart(&after[0], &before[0]) > CLOSE,
        "the finger brings up the lock's own keyboard"
    );
    type_and_enter(&mut session, "sesame");
    pump(&mut session, &mut [], |session, _| {
        !session.compositor().locked()
    });
}

/// A touch-only person who mistypes tries again on the screen's own keys: once the screen has
/// said the password was wrong, the keys they press next reach the session, and the right
/// password unlocks it.
#[test]
fn a_second_try_on_the_lock_keys_after_a_wrong_password_unlocks() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = tilo_test_env::held_wall_clock();
    let home = private_home();
    let mut session = crate::common::headless_on(
        &[OutputConfig::new(DISPLAY, 390, 844)],
        Options {
            user: "ada".to_owned(),
            verifier: std::sync::Arc::new(Sesame),
            collab: false,
            app_socket: AppSocket::At(home.path().join("collab.sock")),
            ..Options::default()
        },
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let shots = pictures(&mut session, &[DISPLAY]);
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    until_drawn(&mut session, &[DISPLAY], &shots);
    // A finger on the ground brings up the keys.
    super::keyboard::finger(&mut session, (195.0, 100.0));
    left_alone(&mut session, Duration::from_millis(300));
    let press = |session: &mut Session, key: &str| {
        let (x0, y0, x1, y1) = pad_key(session, key)
            .unwrap_or_else(|| panic!("the pad shows {key:?}: {:?}", lock_words(session)));
        super::keyboard::finger(session, (f64::midpoint(x0, x1), f64::midpoint(y0, y1)));
    };
    for key in ["o", "m", "e", "g", "a", "Unlock"] {
        press(&mut session, key);
    }
    pump(&mut session, &mut [], |session, _| {
        lock_says(session, "Wrong password.").is_some()
    });
    until_still(&mut session, DISPLAY);

    for key in ["s", "e", "s", "a", "m", "e", "Unlock"] {
        press(&mut session, key);
    }
    let deadline = tilo_test_env::hang_deadline();
    while session.compositor().locked() {
        let reading = session.read(LOCK).expect("the session publishes the lock");
        assert!(
            Instant::now() < deadline,
            "the second try on the keys never reached the session: the lock reads {reading}"
        );
        session.step(REFRESH).expect("a turn of the session");
    }
}

/// Where the pad's key `name` stands: a button the lock screen names so, the last one it shows,
/// as the pad stands under the prompt.
fn pad_key(session: &Session, name: &str) -> Option<(f64, f64, f64, f64)> {
    session.a11y_windows().into_iter().find_map(|(_, _, tree)| {
        tree.nodes
            .into_iter()
            .filter(|(_, node)| {
                node.role() == ui::accesskit::Role::Button && node.label() == Some(name)
            })
            .filter_map(|(_, node)| node.bounds())
            .next_back()
            .map(|rect| (rect.x0, rect.y0, rect.x1, rect.y1))
    })
}

/// A touch-only person puts the keys away with the pad's own key, and the device's power stays in
/// reach while they stand: the pad covers the ground, so nothing else they can press hides it.
#[test]
fn a_finger_puts_the_keys_away_with_the_pads_own_key() {
    const DISPLAY: &str = "HEADLESS-1";
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = tilo_test_env::held_wall_clock();
    let home = private_home();
    let mut session = crate::common::headless_on(
        &[OutputConfig::new(DISPLAY, WIDTH, HEIGHT)],
        Options {
            user: "ada".to_owned(),
            verifier: std::sync::Arc::new(Sesame),
            collab: false,
            app_socket: AppSocket::At(home.path().join("collab.sock")),
            ..Options::default()
        },
    );
    let _client = mapped(&mut session, "org.example.Terminal");
    let shots = pictures(&mut session, &[DISPLAY]);
    invoke(&mut session, tilo_session::SESSION_RESOURCE, "lock");
    pump(&mut session, &mut [], |session, _| {
        session.compositor().locked()
    });
    until_drawn(&mut session, &[DISPLAY], &shots);
    let before = pictures(&mut session, &[DISPLAY]);

    let ground = (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 8.0);
    super::keyboard::finger(&mut session, ground);
    left_alone(&mut session, Duration::from_millis(300));
    let up = pictures(&mut session, &[DISPLAY]);
    assert!(
        apart(&up[0], &before[0]) > CLOSE,
        "the finger brings up the lock's own keyboard"
    );
    for control in ["Hide keyboard", "Suspend", "Restart", "Shut down"] {
        assert!(
            session.controls().iter().any(|shown| shown.name == control),
            "the keys are up and {control:?} is in reach"
        );
    }

    let (x0, y0, x1, y1) = lock_place(&session, "Hide keyboard")
        .expect("the pad names its own hide key where it stands");
    super::keyboard::finger(&mut session, (f64::midpoint(x0, x1), f64::midpoint(y0, y1)));
    pump(&mut session, &mut [], |session, _| {
        let now = pictures(session, &[DISPLAY]);
        apart(&now[0], &before[0]) < CLOSE
    });
}
