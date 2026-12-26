//! A person goes through setup as setup's app draws it, in a real session: each step's title
//! shows, and each press lands on the control the person reads, by the words it shows them, a key
//! or the pointer.

#![cfg(target_os = "linux")]

use std::time::Duration;

use tilo_compositor::{InputEvent, OutputConfig};
use tilo_onboarding_session::ceremony::Ceremony;
use tilo_onboarding_session::identity::MintedIdentity;
use tilo_session::{BeforeShell, Options, Session};
use ui::window_targets::TargetAction;

use crate::common::{BTN_LEFT, KEY_ESCAPE, click, headless, key, type_text, until};

const INTRO: &str = "Welcome to Tilo";
const USE_CODE: &str = "Use a code from another device";
const PROTECT: &str = "Protect your Tilo identity";
const CREATE_NEW: &str = "Create a new identity";
const USE_EXISTING: &str = "Use my existing Tilo identity";
const UNDERSTOOD: &str =
    "I understand that losing this device without a backup means losing this identity.";
const CREATE: &str = "Create local identity";
/// The backup step's way on while no backup is saved: the offer is never forced.
const LATER: &str = "Later";
/// What the backup step says leaving it for later means.
const BACKUP_OFFERED: &str =
    "Your identity is only on this computer. You can back it up later in Devices.";
const BACKUP_STEP: &str = "Back up your Tilo identity";
const WELCOME: &str = "Make Tilo yours";
const FINISH: &str = "Continue to desktop";

/// Setup at its first page, whose identity is made in memory rather than on disk.
fn ceremony() -> (Ceremony, tilo_test_env::TestHome) {
    let home = tilo_test_env::TestHome::new().expect("a home");
    let record = home.config().join("tilo/identity/primary.json");
    let ceremony = Ceremony::with_minter(Box::new(move || {
        Ok(MintedIdentity {
            fingerprint: "ab".repeat(32),
            path: record.clone(),
        })
    }));
    (ceremony, home)
}

/// A session standing setup's `ceremony` in front of the shell.
fn session_with(ceremony: Ceremony) -> Session {
    let mut session = headless(Options {
        setup: Some(BeforeShell::Ceremony(Box::new(ceremony))),
        collab: false,
        ..Options::default()
    });
    session.step(Duration::from_millis(1)).expect("a frame");
    assert!(session.setup_up(), "setup stands in front of the shell");
    session
}

use crate::common::helpers::says;

fn offers(session: &Session, name: &str) -> bool {
    session
        .controls()
        .iter()
        .any(|control| control.name == name)
}

/// Wait until setup shows `title`.
#[track_caller]
fn shows(session: &mut Session, title: &str) {
    until(session, &format!("setup shows {title:?}"), |session| {
        says(session, title)
    });
}

/// Wait until setup no longer shows `title`.
#[track_caller]
fn leaves(session: &mut Session, title: &str) {
    until(session, &format!("setup leaves {title:?}"), |session| {
        !says(session, title)
    });
}

/// Run a few frames, for a press that should change nothing to have had its chance to.
fn settle(session: &mut Session) {
    for _ in 0..5 {
        session.step(Duration::from_millis(1)).expect("a frame");
    }
}

/// Press the control the person reads as `name`, once setup shows it.
#[track_caller]
fn press(session: &mut Session, name: &str) {
    until(session, &format!("setup offers {name:?}"), |session| {
        offers(session, name)
    });
    session
        .press_action(
            name,
            TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .unwrap_or_else(|why| panic!("pressing {name:?}: {why}"));
    session.step(Duration::from_millis(1)).expect("a frame");
}

/// Assert the control the person reads as `name` stands dimmed: a press of it is refused.
#[track_caller]
fn dimmed(session: &mut Session, name: &str) {
    until(session, &format!("setup offers {name:?}"), |session| {
        offers(session, name)
    });
    assert!(
        session
            .press_action(
                name,
                TargetAction::Activate,
                tilo_session_core::surfaces::PressBy::Caller
            )
            .is_err(),
        "{name:?} cannot be pressed yet"
    );
    settle(session);
}

/// Where the control `name` stands on screen.
#[track_caller]
fn rect_of(session: &mut Session, name: &str) -> (f64, f64, f64, f64) {
    until(session, &format!("setup offers {name:?}"), |session| {
        offers(session, name)
    });
    session
        .controls()
        .into_iter()
        .find(|control| control.name == name)
        .map(|control| control.rect)
        .expect("the control just listed")
}

/// From the first page to the backup step: create an identity, having accepted that it is the
/// person's to protect.
fn to_backup(session: &mut Session) {
    create_identity(session);
    shows(session, BACKUP_STEP);
}

fn create_identity(session: &mut Session) {
    shows(session, INTRO);
    press(session, CREATE_NEW);
    shows(session, PROTECT);
    press(session, UNDERSTOOD);
    press(session, CREATE);
}

/// Exercise the installed guest's keyboard route before building a disk. Only the identity
/// minter and the optional system download are substituted.
#[test]
fn keyboard_defers_media_and_takes_the_tour() {
    use crate::common::KEY_ENTER;
    use crate::common::helpers::chord;
    use crate::common::switcher::{KEY_LEFTSHIFT, KEY_TAB};
    use os_actions::codec_pack::CodecPackStatus;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tilo_onboarding_session::ceremony::CodecSetup;

    let _settled = tilo_ui_base::motion::testing::settled();
    let (ceremony, _home) = ceremony();
    let requested = Arc::new(AtomicBool::new(false));
    let worker = Arc::clone(&requested);
    let codecs = CodecSetup::with(
        Arc::new(|| CodecPackStatus::parse(r#"{"state":"not-installed"}"#)),
        Arc::new(move |_| {
            worker.store(true, Ordering::Relaxed);
            Ok(())
        }),
    );
    let mut session = session_with(ceremony.with_codec_setup(codecs));
    create_identity(&mut session);
    shows(&mut session, BACKUP_OFFERED);
    for _ in 0..4 {
        key(&mut session, KEY_TAB);
    }
    key(&mut session, KEY_ENTER);
    assert!(offers(&session, "Not now"));
    key(&mut session, KEY_ESCAPE);
    assert!(offers(&session, "Take a tour"));
    chord(&mut session, &[KEY_LEFTSHIFT, KEY_TAB]);
    for title in [
        "Everything is close at hand",
        "A place for each kind of work",
        "Sharing stays deliberate",
        "Your first five minutes",
    ] {
        key(&mut session, KEY_ENTER);
        assert!(
            says(&session, title),
            "Return should show {title:?}, got {:?}",
            session.accessible_labels()
        );
    }
    key(&mut session, KEY_ENTER);
    assert!(!session.setup_up(), "the tour gives the desktop back");
    assert!(!requested.load(Ordering::Relaxed), "no download requested");
}

/// From the first page to the desktop: create an identity, accept that it is the person's to
/// protect, leave the backup for later, and enter the desktop.
#[test]
fn a_person_creates_an_identity_and_reaches_the_desktop_by_what_setup_shows() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (ceremony, _home) = ceremony();
    let mut session = session_with(ceremony);
    to_backup(&mut session);
    press(&mut session, LATER);
    shows(&mut session, WELCOME);
    press(&mut session, FINISH);
    until(&mut session, "setup gives the desktop back", |session| {
        !session.setup_up()
    });
}

/// A setup whose identity is made in memory, ending on the hand-off with `Windows`'s things on
/// offer: the hand-off's row for bringing them over shows only when setup found a system to
/// bring them from.
fn hand_off() -> Ceremony {
    let record = std::env::temp_dir().join("tilo-setup-walk/primary.json");
    Ceremony::with_minter(Box::new(move || {
        Ok(MintedIdentity {
            fingerprint: "ab".repeat(32),
            path: record.clone(),
        })
    }))
    .with_old_system(Some("Windows".to_owned()))
}

const ACCOUNTS: &str = "Connect your accounts";

/// Start with the real launcher and the destination app beside the desktop.
fn at_the_hand_off(app: &str) -> crate::common::linked::Fixture {
    let mut fixture = crate::common::linked::Builder::installing(format!("so.tilo.{app}"))
        .setup(BeforeShell::Ceremony(Box::new(hand_off())))
        .only_this_app()
        .start();
    let session = &mut fixture.session;
    until(session, "the shell's record kept", |session| {
        session.shell_record_kept()
    });
    until(session, "the desktop under setup", |session| {
        session.shell_control("Open an app").is_some()
    });
    session.step(Duration::from_millis(1)).expect("a frame");
    assert!(session.setup_up(), "setup stands in front of the shell");
    to_backup(session);
    press(session, LATER);
    shows(session, WELCOME);
    fixture
}

/// Closing setup alone would also pass if the shell dropped the requested app.
#[track_caller]
fn opens_from_setup(session: &mut Session, row: &str, app: &str) {
    let expected = format!("so.tilo.{app}");
    until(session, &format!("{row} opens {expected}"), |session| {
        !session.setup_up()
            && crate::common::places(session)
                .iter()
                .any(|place| place.shows == expected)
    });
    // The shell exposes the active pane in the title of the separate Settings window.
    if row == ACCOUNTS {
        shows(session, "Accounts — Settings");
    }
    assert!(
        session.shell_refusals().is_empty(),
        "{row}: {:?}",
        session.shell_refusals()
    );
}

fn hand_off_to(row: &str, app: &str) -> crate::common::linked::Fixture {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut fixture = at_the_hand_off(app);
    press(&mut fixture.session, row);
    opens_from_setup(&mut fixture.session, row, app);
    fixture
}

#[test]
fn hand_off_opens_migration() {
    let mut fixture = hand_off_to("Bring your things from Windows", "migrate");
    // A tab alone can appear before the workspace accepts the app.
    fixture.until_published("so.tilo.migrate");
}

#[test]
fn hand_off_opens_account_settings() {
    hand_off_to(ACCOUNTS, "settings");
}

#[test]
fn hand_off_opens_assistant() {
    let mut fixture = hand_off_to("Get help from Assistant", "assistant");
    fixture.until_published(tilo_app_id::apps::ASSISTANT);
    assert!(fixture.session.shell_refusals().is_empty());
    assert!(
        fixture
            .published(tilo_app_id::apps::ASSISTANT)
            .iter()
            .any(|action| {
                action.address.resource == tilo_app_id::assistant::ROOT
                    && action.address.action == tilo_app_id::assistant::SETUP_HELP
            })
    );
}

#[test]
fn hand_off_opens_store() {
    let mut fixture = hand_off_to("Choose apps in the Store", "store");
    fixture.until_published("so.tilo.store");
}

#[test]
fn tour_opens_account_settings_by_pointer() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut fixture = at_the_hand_off("settings");
    press(&mut fixture.session, "Take a tour");
    for _ in 0..3 {
        press(&mut fixture.session, "Continue");
    }
    shows(&mut fixture.session, "Your first five minutes");
    crate::common::press_control(&mut fixture.session, ACCOUNTS);
    opens_from_setup(&mut fixture.session, ACCOUNTS, "settings");
}

/// The desktop and the first app must both use the person just made, without a second login.
/// Each route starts on its own empty computer so neither inherits a working app connection.
mod first_login {
    use super::*;
    use crate::common::{LAUNCHER_SEARCH, NOTES, linked::Builder, places};

    fn first_open(open: impl FnOnce(&mut Session)) {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut fixture = Builder::first_login(NOTES);
        let home = tilo_action_policy::roles::workspace_of_person(&fixture.person_id)
            .expect("the new person's workspace");
        assert_eq!(fixture.workspace, home);
        let session = &mut fixture.session;

        shows(session, BACKUP_STEP);
        press(session, LATER);
        until(session, "the codecs offer or the hand-off", |s| {
            offers(s, "Not now") || offers(s, FINISH)
        });
        if offers(session, "Not now") {
            press(session, "Not now");
        }
        shows(session, WELCOME);
        press(session, FINISH);
        until(session, "the empty desktop", |s| {
            !s.setup_up() && s.shell_control("Open an app").is_some()
        });
        assert!(places(session).is_empty());

        open(session);
        until(session, "the first launch", |s| {
            assert!(s.shell_refusals().is_empty(), "{:?}", s.shell_refusals());
            places(s).iter().any(|p| p.shows == NOTES)
        });
        // A tab can precede a failed broker connection. Require the window and a write
        // acknowledged by the appearance of a new note's own actions in this workspace.
        fixture.until_in_front(NOTES);
        let book = fixture.until_publishing(NOTES, "Notebook", "new_note");
        assert!(
            !fixture
                .published(NOTES)
                .iter()
                .any(|d| d.address.action == "retitle")
        );
        fixture
            .invoke(NOTES, &book, "new_note")
            .expect("create a note");
        fixture.until_publishing(NOTES, "Note", "retitle");
        assert_eq!(fixture.session.workspace_in_front(), Some(home));
        let refusals = fixture.session.shell_refusals();
        assert!(refusals.is_empty(), "{refusals:?}");
    }

    #[test]
    fn notes_card() {
        first_open(|session| crate::common::press(session, "Notes"));
    }

    #[test]
    fn apps_list() {
        first_open(|session| {
            crate::common::press(session, "Open an app");
            until(session, "the launcher", |s| {
                s.shell_control(LAUNCHER_SEARCH).is_some()
            });
            crate::launch::choose(session, "notes", "Notes");
        });
    }
}

/// Creating waits for the acknowledgement, and a click on the acknowledgement's words, not only
/// on its box, is what ticks it.
#[test]
fn creating_waits_for_the_acknowledgement_its_words_tick() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (ceremony, _home) = ceremony();
    let mut session = session_with(ceremony);
    shows(&mut session, INTRO);
    press(&mut session, CREATE_NEW);
    shows(&mut session, PROTECT);

    dimmed(&mut session, CREATE);
    assert!(
        says(&session, PROTECT),
        "nothing is created before the person acknowledged it"
    );

    // The mark the person sees: the acknowledgement's box, read as assistive technology reads it.
    let marked = |session: &Session| {
        session.a11y_windows().iter().any(|(_, _, tree)| {
            tree.nodes.iter().any(|(_, node)| {
                node.label() == Some(UNDERSTOOD)
                    && node.toggled() == Some(ui::accesskit::Toggled::True)
            })
        })
    };
    // The pointer lands on the sentence, well past the box at its leading edge: the words tick
    // it as the box does, as one row.
    let (x, y, width, height) = rect_of(&mut session, UNDERSTOOD);
    click(&mut session, (x + width * 0.75, y + height / 2.0));
    until(
        &mut session,
        "a press on the sentence ticks it",
        |session| marked(session),
    );
    click(&mut session, (x + 8.0, y + height / 2.0));
    until(
        &mut session,
        "a press on the box ticks it off again",
        |session| !marked(session),
    );
    click(&mut session, (x + width * 0.75, y + height / 2.0));
    until(&mut session, "the sentence ticks it back on", |session| {
        marked(session)
    });
    press(&mut session, CREATE);
    shows(&mut session, BACKUP_STEP);
}

/// A file needs its own passphrase. Paper recovery and signing in from another
/// device should not ask for one.
#[test]
fn choosing_an_encrypted_file_reveals_its_passphrase_fields() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (ceremony, _home) = ceremony();
    let mut session = session_with(ceremony);
    to_backup(&mut session);
    assert!(offers(&session, "Save an encrypted file"));
    press(&mut session, "Save an encrypted file");
    for label in [
        "New backup passphrase",
        "Confirm new backup passphrase",
        "Save backup…",
        "Back",
    ] {
        assert!(offers(&session, label), "missing {label}");
    }
    press(&mut session, "Back");
    assert!(!offers(&session, "New backup passphrase"));
    assert!(offers(&session, LATER));
}

/// Leaving the backup for later is one press, and the page says what that means before the person
/// makes it: the offer is never forced, and nothing but Later leads on from the step.
#[test]
fn leaving_the_backup_for_later_says_what_it_means_and_takes_one_press() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (ceremony, _home) = ceremony();
    let mut session = session_with(ceremony);
    to_backup(&mut session);

    assert!(
        says(&session, BACKUP_OFFERED),
        "the backup step says what leaving it for later means"
    );
    assert!(offers(&session, "Write down a recovery key"));
    assert!(offers(&session, "Already use Tilo?"));
    assert!(!offers(&session, "New backup passphrase"));
    assert!(
        !offers(&session, "Continue without backup"),
        "no second way passes the backup without saying what that means"
    );
    // Escape is no way past it either: the step stands.
    key(&mut session, KEY_ESCAPE);
    settle(&mut session);
    shows(&mut session, BACKUP_STEP);

    press(&mut session, LATER);
    shows(&mut session, WELCOME);
    assert!(
        !says(&session, BACKUP_STEP),
        "the backup step is behind the person"
    );
}

/// A press that moves setup to another page offers that page to a listing at once: the listing
/// serves what the press asked and reads the page the press moved to, never the one it left, so a
/// control a listing names is one the person can still press.
#[test]
fn the_page_a_press_moves_setup_to_is_offered_at_once() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (ceremony, _home) = ceremony();
    let mut session = session_with(ceremony);
    to_backup(&mut session);
    let (x, y, width, height) = rect_of(&mut session, LATER);
    let at = (x + width / 2.0, y + height / 2.0);
    // The person's click on the control, then the one frame that takes it: no pass serves what
    // the press asked between that frame and the listing.
    session
        .compositor()
        .input(InputEvent::PointerMotion { x: at.0, y: at.1 })
        .expect("the pointer over the control");
    session
        .compositor()
        .input(InputEvent::PointerButton {
            button: BTN_LEFT,
            pressed: true,
        })
        .expect("the press");
    session
        .compositor()
        .input(InputEvent::PointerButton {
            button: BTN_LEFT,
            pressed: false,
        })
        .expect("the release");
    session
        .step(Duration::from_millis(1))
        .expect("the frame the press takes");
    assert!(
        offers(&session, FINISH),
        "the hand-off the press moved to is offered by the listing that took the press"
    );
    assert!(
        !offers(&session, LATER),
        "the backup the person left is no longer offered"
    );
}

/// Escape goes back where the step can still go back (the ways to bring an existing identity, and
/// the page saying nobody can recover it), and does nothing where there is no way back.
#[test]
fn escape_goes_back_only_where_setup_can_go_back() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (ceremony, _home) = ceremony();
    let mut session = session_with(ceremony);
    shows(&mut session, INTRO);

    key(&mut session, KEY_ESCAPE);
    settle(&mut session);
    assert!(
        offers(&session, CREATE_NEW),
        "the first page has nothing to go back to"
    );

    press(&mut session, USE_EXISTING);
    shows(&mut session, USE_CODE);
    for (way, title) in [
        (USE_CODE, "Link this device"),
        (
            "Enter your recovery key",
            "Type or paste the 24 words in order.",
        ),
        (
            "Restore from a backup",
            "Choose your Tilo backup or enter its path.",
        ),
    ] {
        press(&mut session, way);
        shows(&mut session, title);
        key(&mut session, KEY_ESCAPE);
        shows(&mut session, USE_CODE);
        leaves(&mut session, title);
    }
    key(&mut session, KEY_ESCAPE);
    shows(&mut session, INTRO);
    leaves(&mut session, USE_CODE);

    press(&mut session, CREATE_NEW);
    shows(&mut session, PROTECT);
    key(&mut session, KEY_ESCAPE);
    shows(&mut session, INTRO);
    leaves(&mut session, PROTECT);

    to_backup(&mut session);
    key(&mut session, KEY_ESCAPE);
    settle(&mut session);
    assert!(
        offers(&session, LATER),
        "the identity exists: Escape does not take the backup step away"
    );
}

/// Escape gives the desktop back from every page, including the final Enter Tilo action.
#[test]
fn escape_skips_the_tour() {
    let _settled = tilo_ui_base::motion::testing::settled();
    for pages_on in 0..=3 {
        let mut session = session_with(Ceremony::new_tour());
        shows(&mut session, "Everything is close at hand");
        for _ in 0..pages_on {
            assert!(
                offers(&session, "Skip tour"),
                "every tour page offers Skip tour"
            );
            press(&mut session, "Continue");
        }
        let exit = if pages_on == 3 {
            "Enter Tilo"
        } else {
            "Skip tour"
        };
        assert!(offers(&session, exit));
        key(&mut session, KEY_ESCAPE);
        until(
            &mut session,
            &format!("the tour is skipped from page {}", pages_on + 1),
            |session| !session.setup_up(),
        );
    }
}

/// Whether a field of setup's holds `text`, as a screen reader reads its value.
fn field_holds(session: &Session, text: &str) -> bool {
    session.a11y_windows().iter().any(|(_, _, tree)| {
        tree.nodes
            .iter()
            .any(|(_, node)| node.value().is_some_and(|value| value == text))
    })
}

/// A backup's path typed by hand is setup's to restore from, as one picked in the picker is: the
/// restore waits for it, the field keeps what the person typed, and a file that is not there is
/// named as the reason it could not be connected.
#[test]
fn a_backup_path_typed_by_hand_is_restored_from() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (ceremony, home) = ceremony();
    let mut session = session_with(ceremony);
    press(&mut session, USE_EXISTING);
    press(&mut session, "Can’t paste a code here?");
    shows(&mut session, "Save the encrypted file to a drive");
    press(&mut session, "Restore from a backup");
    shows(&mut session, "Choose your Tilo backup or enter its path.");
    dimmed(&mut session, "Restore identity");

    for (label, role) in [
        ("Backup file", ui::accesskit::Role::TextInput),
        ("Backup passphrase", ui::accesskit::Role::PasswordInput),
    ] {
        assert!(
            session.a11y_windows().iter().any(|(_, _, tree)| {
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.role() == role && node.label() == Some(label))
            }),
            "the editable field must be named {label}, even when empty"
        );
    }

    // The path field stands just before Browse on its row.
    let (x, y, _, h) = rect_of(&mut session, "Browse");
    click(&mut session, (x - 24.0, y + h / 2.0));
    let typed = home.config().join("no-such-backup.tilo-identity");
    let typed = typed.to_str().expect("a test path is UTF-8");
    type_text(&mut session, typed);
    until(&mut session, "the field holds the typed path", |session| {
        field_holds(session, typed)
    });

    press(&mut session, "Restore identity");
    shows(&mut session, "That identity could not be connected");
    assert!(
        field_holds(&session, typed),
        "what the person typed stays in the field after setup answered it"
    );
}

/// A code that cannot be redeemed here leads the nearby page with why, and the field resets.
#[test]
fn the_nearby_page_says_why_a_join_did_not_start() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (ceremony, _home) = ceremony();
    let mut session = session_with(ceremony);
    press(&mut session, USE_EXISTING);
    press(&mut session, USE_CODE);
    shows(&mut session, "Link this device");
    dimmed(&mut session, "Join");
    let field = session
        .a11y_windows()
        .iter()
        .find_map(|(_, _, tree)| {
            tree.nodes.iter().find_map(|(_, node)| {
                if node.role() == ui::accesskit::Role::PasswordInput
                    && node.label() == Some("Code from your other device")
                {
                    node.bounds()
                } else {
                    None
                }
            })
        })
        .expect("the code field must be masked and labelled");
    click(
        &mut session,
        (field.x0.midpoint(field.x1), field.y0.midpoint(field.y1)),
    );
    type_text(&mut session, "   ");
    key(&mut session, crate::common::KEY_ENTER);
    dimmed(&mut session, "Join");
    assert!(!says(&session, "Adding a computer is unavailable here"));
    type_text(&mut session, "test-code");
    key(&mut session, crate::common::KEY_ENTER);
    // This setup holds no device identity to join with: the banner names that cause.
    shows(&mut session, "Adding a computer is unavailable here");
    dimmed(&mut session, "Join");
    assert!(!offers(&session, "Cancel"), "no join runs to cancel");
}

/// Large text on a small display.
fn large_text() -> ui::application::ComponentRunnerInputs {
    let mut inputs = ui::headless::fixture_runner_inputs();
    inputs.theme = inputs.theme.with_text_scale(1.5);
    inputs.text_renderer.set_text_scale(1.5);
    inputs
}

/// Assert the control `name` stands whole on an 800 by 600 display.
#[track_caller]
fn on_small_display(session: &mut Session, name: &str) {
    let (x, y, width, height) = rect_of(session, name);
    assert!(
        x >= 0.0 && y >= 0.0 && x + width <= 800.0 && y + height <= 600.0 && width > 0.0,
        "{name:?} stands whole on the display: {:?}",
        (x, y, width, height)
    );
}

/// On a small display with large text, every step's way on stays on screen, the existing
/// identity's ways in and out included: the page scrolls, its actions do not.
#[test]
fn every_way_on_stays_on_a_small_display_with_large_text() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let small = [OutputConfig::new("HEADLESS-1", 800, 600)];
    let (ceremony, _home) = ceremony();
    let mut session = Session::headless(
        Options {
            presentation: large_text,
            setup: Some(BeforeShell::Ceremony(Box::new(ceremony))),
            collab: false,
            ..Options::default()
        },
        &small,
    )
    .expect("session");
    session.step(Duration::from_millis(1)).expect("a frame");
    shows(&mut session, INTRO);
    on_small_display(&mut session, USE_EXISTING);
    press(&mut session, USE_EXISTING);
    shows(&mut session, USE_CODE);
    for (way, on) in [
        (USE_CODE, "Join"),
        ("Enter your recovery key", "Restore identity"),
        ("Restore from a backup", "Restore identity"),
    ] {
        on_small_display(&mut session, way);
        press(&mut session, way);
        on_small_display(&mut session, on);
        on_small_display(&mut session, "Back");
        press(&mut session, "Back");
    }
    on_small_display(&mut session, "Back");
    press(&mut session, "Back");
    on_small_display(&mut session, CREATE_NEW);
    press(&mut session, CREATE_NEW);
    on_small_display(&mut session, UNDERSTOOD);
    on_small_display(&mut session, CREATE);
    press(&mut session, UNDERSTOOD);
    press(&mut session, CREATE);
    on_small_display(&mut session, LATER);
    press(&mut session, LATER);
    on_small_display(&mut session, FINISH);
    assert!(offers(&session, "Take a tour"));
    drop(session);

    let mut tour = Session::headless(
        Options {
            presentation: large_text,
            setup: Some(BeforeShell::Ceremony(Box::new(Ceremony::new_tour()))),
            collab: false,
            ..Options::default()
        },
        &small,
    )
    .expect("session");
    tour.step(Duration::from_millis(1)).expect("a frame");
    for _ in 0..3 {
        on_small_display(&mut tour, "Skip tour");
        press(&mut tour, "Continue");
    }
    on_small_display(&mut tour, "Back");
    on_small_display(&mut tour, "Enter Tilo");
}
