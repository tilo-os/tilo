//! The shortcut guide: F1 and the desktop's help chord put it up over the display the person is
//! working on, filled with the chords the session answers now, and the same key, Escape or its Done
//! take it down again. A navigation shortcut is changed from the guide: picked with Tab and Enter,
//! the next chord becomes its keys, and the session answers it at once and in every session after.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use settings_store::hardware::{KeyChord, ShortcutAction, ShortcutConfig};
use tilo_actions::ResourceSpec;
use tilo_compositor::{InputEvent, OutputConfig, Screenshot};
use tilo_session::{Options, Session, SessionConfig};
use tilo_session_core::desktop::verbs::{CHROME_RESOURCE, DISPLAY_KIND};
use tilo_ui_base::{input::KeyLegend, input::KeyboardBinding, input::KeyboardModifier};

const WIDTH: i32 = 1000;
const HEIGHT: i32 = 700;

/// What a key sends, evdev codes.
const KEY_ESCAPE: u32 = 1;
const KEY_LEFT_CTRL: u32 = 29;
const KEY_K: u32 = 37;
const KEY_LEFT_SHIFT: u32 = 42;
const KEY_SLASH: u32 = 53;
const KEY_LEFT_ALT: u32 = 56;
const KEY_SPACE: u32 = 57;
const KEY_F1: u32 = 59;
const KEY_UP: u32 = 103;
const KEY_PAGEUP: u32 = 104;
const KEY_LEFT_META: u32 = 125;

/// The guide's resource.
const GUIDE: &str = "desktop:shortcut-guide";

/// The shortcut table is the person's settings, and the tests that change it save there: they take
/// turns rather than overwrite each other's table.
static SHORTCUTS: Mutex<()> = Mutex::new(());

/// The lock, with the settings holding the defaults a fresh device has.
fn take_turns() -> MutexGuard<'static, ()> {
    let guard = SHORTCUTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The test process stands for the person's process beside the session, saving the table
    // before any session of its own installs settings: it registers the source such a process's
    // starter registers ([`settings_store::register_outside`]), so the save is kept on the device
    // for the session the test starts next.
    settings_store::register_outside();
    ShortcutConfig::default()
        .save()
        .expect("a fresh shortcut table");
    guard
}

/// A session with the person's own settings: the sections' own provider, as the session binary
/// mounts it (`main.rs`), so the shell's hint asks find the actions they name.
fn session_with(config: SessionConfig, outputs: &[OutputConfig]) -> Session {
    let mut session = crate::common::headless_on(
        outputs,
        Options {
            collab: false,
            config,
            services: vec![Box::new(settings_sections::service::SettingsService::new())],
            ..Options::default()
        },
    );
    session.step(Duration::from_millis(1)).expect("step");
    // The workspace the session starts with stands before anything is asked of the desktop: a
    // test that opens another goes back to this one, and a test that read it earlier would wait
    // on no workspace at all.
    until(&mut session, |session| workspace(session).is_some());
    session
}

/// Whether the shell draws `text` anywhere, as assistive technology reads it.
fn shows(session: &Session, text: &str) -> bool {
    session.a11y_windows().into_iter().any(|(_, _, tree)| {
        tree.nodes
            .iter()
            .any(|(_, node)| node.label().is_some_and(|label| label.contains(text)))
    })
}

fn one_display() -> Session {
    session_with(
        SessionConfig::default(),
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
    )
}

/// Two displays side by side.
fn docked() -> Session {
    session_with(
        SessionConfig::default(),
        &[
            OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT).at(0, 0),
            OutputConfig::new("HEADLESS-2", WIDTH, HEIGHT).at(WIDTH, 0),
        ],
    )
}

/// Press or release `keycode` and let the session carry it out.
fn key(session: &mut Session, keycode: u32, pressed: bool) {
    session
        .compositor()
        .input(InputEvent::Key { keycode, pressed })
        .expect("the key");
    session.step(Duration::from_millis(1)).expect("step");
}

fn tap(session: &mut Session, keycode: u32) {
    key(session, keycode, true);
    key(session, keycode, false);
}

/// Press `keys` together, then let go of them in reverse.
fn chord(session: &mut Session, keys: &[u32]) {
    for keycode in keys {
        key(session, *keycode, true);
    }
    for keycode in keys.iter().rev() {
        key(session, *keycode, false);
    }
}

/// Step the session until `done` holds.
#[track_caller]
fn until(session: &mut Session, mut done: impl FnMut(&Session) -> bool) {
    crate::common::wait_for(session, "what the test asked for", |session| {
        done(session).then_some(())
    });
}

/// One shortcut of a navigation row, as the guide publishes it.
#[derive(Clone, Debug, serde::Deserialize)]
struct Shortcut {
    action: String,
    label: String,
    keys: Vec<String>,
}

impl Shortcut {
    /// The chord its keys name.
    fn keys(&self) -> KeyboardBinding {
        KeyboardBinding::from_keys(self.keys.iter().map(String::as_str))
    }
}

/// A navigation row: its two shortcuts, and whether either differs from its default.
#[derive(Clone, Debug, serde::Deserialize)]
struct Pair {
    previous: Shortcut,
    next: Shortcut,
    changed: bool,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct Keys {
    keys: Vec<String>,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct Row {
    label: String,
    keys: Vec<Keys>,
}

/// One gesture of the touchscreen's part of the guide.
#[derive(Clone, Debug, serde::Deserialize)]
struct TouchRow {
    label: String,
    gesture: String,
    fingers: i64,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct Touch {
    intro: String,
    rows: Vec<TouchRow>,
}

/// What hosts the session and the keys it keeps.
#[derive(Clone, Debug, serde::Deserialize)]
struct HostKeys {
    host: String,
    keys: Vec<String>,
    note: String,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct Group {
    rows: Vec<Row>,
}

/// The guide as the session publishes it to the shell and to anyone reading
/// `desktop:shortcut-guide`.
#[derive(Clone, Debug, serde::Deserialize)]
struct Guide {
    open: bool,
    modality: String,
    pairs: Vec<Pair>,
    groups: Vec<Group>,
    notes: Vec<String>,
    listening: Option<String>,
    refused: Option<String>,
    feedback: Option<String>,
    touch: Option<Touch>,
    host: Option<HostKeys>,
}

/// What the guide shows now.
fn guide(session: &Session) -> Guide {
    let reading = session
        .read(GUIDE)
        .expect("the session publishes its shortcut guide");
    serde_json::from_value(reading).expect("the guide reads as published")
}

fn up(session: &Session) -> bool {
    guide(session).open
}

/// Whether the shell draws the guide: its Done, somewhere on screen.
fn drawn(session: &Session) -> Option<(f64, f64, f64, f64)> {
    session.shell_control("Done")
}

/// The displays the shell publishes, in reading order.
fn displays(session: &Session) -> Vec<ResourceSpec> {
    fn find(resources: &[ResourceSpec], hit: &dyn Fn(&ResourceSpec) -> bool) -> Vec<ResourceSpec> {
        resources
            .iter()
            .flat_map(|resource| {
                let mut found = find(&resource.children, hit);
                if hit(resource) {
                    found.insert(0, resource.clone());
                }
                found
            })
            .collect()
    }
    find(&session.resources(), &|resource| {
        resource.kind == DISPLAY_KIND
    })
}

/// Work on the display `index` of the shell, counting from the left.
fn focus(session: &mut Session, index: usize) {
    let display = displays(session)[index].id.clone();
    session
        .invoke(display.as_str(), "focus-display", &serde_json::Map::new())
        .unwrap_or_else(|error| panic!("{display:?} focus: {error:?}"));
    session.step(Duration::from_millis(1)).expect("step");
}

/// A frame of `output` , once the session has drawn what it has.
fn shot(session: &mut Session, output: &str) -> Screenshot {
    session
        .compositor()
        .screenshot(output)
        .unwrap_or_else(|error| panic!("a frame of {output}: {error}"))
}

fn pixel(frame: &Screenshot, x: i32, y: i32) -> [u8; 4] {
    let x = u32::try_from(x).expect("on the output");
    let y = u32::try_from(y).expect("on the output");
    frame.pixel(x, y).expect("a pixel of the frame")
}

/// The keyboard binding a chord spells: `(["Super"], "left")` .
fn binding(modifiers: &[KeyboardModifier], key: &str) -> KeyboardBinding {
    KeyboardBinding::new(modifiers.to_vec(), KeyLegend::from_name(key))
}

/// Every chord the guide's essentials name.
fn essential_chords(guide: &Guide) -> Vec<KeyboardBinding> {
    guide
        .groups
        .iter()
        .flat_map(|group| &group.rows)
        .flat_map(|row| &row.keys)
        .map(|keys| KeyboardBinding::from_keys(keys.keys.iter().map(String::as_str)))
        .collect()
}

/// The guide's row whose first shortcut is `action` .
#[track_caller]
fn pair(guide: &Guide, action: &str) -> Pair {
    guide
        .pairs
        .iter()
        .find(|pair| pair.previous.action == action)
        .unwrap_or_else(|| panic!("the guide has no {action} row"))
        .clone()
}

/// The workspace the person is in, as the shell names it.
fn workspace(session: &Session) -> Option<tilo_desktop_model::WorkspaceId> {
    session.handle().read(|tree| {
        tree.active_workspace()
            .map(tilo_desktop_model::Workspace::id)
    })
}

/// A second workspace, opened the way the bar opens one: the person is then in it, with the one
/// before it to go back to.
fn open_a_workspace(session: &mut Session) -> Option<tilo_desktop_model::WorkspaceId> {
    let before = workspace(session);
    session
        .invoke(CHROME_RESOURCE, "new-workspace", &serde_json::Map::new())
        .expect("the shell opens a workspace");
    until(session, |session| workspace(session) != before);
    assert_ne!(workspace(session), before, "a new workspace opened");
    before
}

/// Whether the shell's launcher stands: the search a Super tap opens, which the shell draws
/// itself (`session.launcher`), where the desktop's own palette once answered it.
fn launcher_up(session: &Session) -> bool {
    session
        .read("desktop:overlays")
        .is_some_and(|reading| reading["here"] == "launcher")
}

/// Press the guide's button named `label` , as a person's assistive tool presses it.
#[track_caller]
fn press(session: &mut Session, label: &str) {
    let (place, node) = session
        .a11y_windows()
        .into_iter()
        .find_map(|(place, _, tree)| {
            tree.nodes
                .iter()
                .find(|(_, node)| {
                    node.role() == ui::accesskit::Role::Button && node.label() == Some(label)
                })
                .map(|(id, _)| (place, *id))
        })
        .unwrap_or_else(|| panic!("the guide shows a button {label:?}"));
    assert!(session.a11y_perform(place, node, &tilo_ui_base::a11y::Action::Activate));
    session.step(Duration::from_millis(1)).expect("step");
}

/// Ask the guide for the new keys of the shortcut `action` , as a person does: they press its
/// keycap.
#[track_caller]
fn listen_for(session: &mut Session, action: &str) {
    let guide_now = guide(session);
    let label = guide_now
        .pairs
        .iter()
        .flat_map(|pair| [&pair.previous, &pair.next])
        .find(|shortcut| shortcut.action == action)
        .unwrap_or_else(|| panic!("the guide has no {action} key"))
        .label
        .clone();
    press(session, &label);
    until(session, |session| {
        guide(session).listening.as_deref() == Some(action)
    });
}

/// Press the Reset a changed row offers, as a person does.
#[track_caller]
fn reset_pair(session: &mut Session, action: &str) {
    press(session, "Reset to default");
    until(session, |session| !pair(&guide(session), action).changed);
}

/// Change the shortcut `action` to `chord` , pressed as a person presses it.
fn rebind(session: &mut Session, action: &str, keys: &[u32]) {
    tap(session, KEY_F1);
    until(session, up);
    listen_for(session, action);
    chord(session, keys);
    until(session, |session| guide(session).listening.is_none());
}

tilo_test_env::scenario! {
    fn the_shortcut_guide_comes_up_filled_and_goes_down;

    phase f1_shows_the_guide_filled_with_the_chords_the_session_answers;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = one_display();
        assert!(!up(&session), "nothing is showing yet");

        tap(&mut session, KEY_F1);
        until(&mut session, up);
        assert!(
            drawn(&session).is_some(),
            "something of the guide is on screen"
        );

        let guide = guide(&session);
        // The pairs are the shortcuts the person can change, in the guide's order,
        // with the chords the session answers them by now.
        let pairs: Vec<&str> = guide
            .pairs
            .iter()
            .map(|pair| pair.previous.action.as_str())
            .collect();
        assert_eq!(
            pairs,
            [
                "focus-previous-window",
                "previous-tab",
                "attach-tab-left",
                "maximize-window",
                "previous-strip",
                "previous-workspace",
                "move-group-left",
                "resize-narrower",
                "move-group-to-previous-strip",
            ]
        );
        assert_eq!(
            guide.pairs[0].previous.keys(),
            binding(&[KeyboardModifier::System], "left"),
            "the live chord, not a default the guide remembers"
        );
        assert!(
            guide.pairs.iter().all(|pair| !pair.changed),
            "nothing is changed out of the box"
        );
        // The essentials name the keys that answer now, the fixed ones included.
        assert!(
            essential_chords(&guide).contains(&binding(&[], "printscreen")),
            "the screenshot key is an essential: {:?}",
            guide.groups
        );
        assert!(
            essential_chords(&guide).contains(&binding(&[KeyboardModifier::System], "space")),
            "so is search: {:?}",
            guide.groups
        );
        assert!(
            !guide.notes.is_empty(),
            "the guide says what else the keys do"
        );
        assert_eq!(guide.listening, None, "no shortcut waits for a chord");

        tap(&mut session, KEY_F1);
        until(&mut session, |session| !up(session));
    }

    phase escape_and_done_take_the_guide_down;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = one_display();

        tap(&mut session, KEY_F1);
        until(&mut session, up);
        tap(&mut session, KEY_ESCAPE);
        until(&mut session, |session| !up(session));

        tap(&mut session, KEY_F1);
        until(&mut session, up);
        done(&mut session);
        until(&mut session, |session| !up(session));
    }

    phase the_shell_draws_the_keys_in_the_persons_words;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = one_display();

        tap(&mut session, KEY_F1);
        until(&mut session, |session| drawn(session).is_some());
        assert_eq!(guide(&session).modality, "keys", "the keyboard leads");
        for words in ["Keyboard shortcuts", "Windows and workspaces", "Switch windows", "Close tab"] {
            assert!(session.shell_says(words), "the guide says {words:?}");
        }
        // Every note is drawn under the essentials.
        for note in guide(&session).notes {
            assert!(session.shell_says(&note), "the guide notes {note:?}");
        }
    }

    phase a_key_waiting_for_its_chord_says_what_to_press_and_how_to_leave;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = one_display();

        tap(&mut session, KEY_F1);
        until(&mut session, |session| drawn(session).is_some());
        listen_for(&mut session, "next-workspace");
        let said = guide(&session)
            .feedback
            .expect("the guide says what to press");
        assert_eq!(said, "Press a new shortcut for “Next workspace”");
        until(&mut session, |session| {
            session.shell_says(&said) && session.shell_says("Cancel")
        });
        tap(&mut session, KEY_ESCAPE);
        until(&mut session, |session| guide(session).feedback.is_none());
        assert!(up(&session), "Escape leaves the wait, not the guide");
    }

    phase an_agent_closes_the_guide_through_the_same_action;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = one_display();

        tap(&mut session, KEY_F1);
        until(&mut session, |session| drawn(session).is_some());
        session
            .invoke(GUIDE, "done", &serde_json::Map::new())
            .expect("the guide's Done is an action like any other");
        until(&mut session, |session| !up(session) && drawn(session).is_none());
    }

    phase the_guide_shows_the_chord_the_person_rebound;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut config = SessionConfig::default();
        let mine = KeyChord::parse("Ctrl+Alt+J").expect("a chord");
        config
            .shortcuts
            .set(ShortcutAction::Search, mine)
            .expect("no other shortcut holds it");
        let mut session = session_with(config, &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)]);

        tap(&mut session, KEY_F1);
        until(&mut session, up);
        let guide = guide(&session);
        let chords = essential_chords(&guide);
        assert!(
            chords.contains(&binding(
                &[KeyboardModifier::Control, KeyboardModifier::Alt],
                "j"
            )),
            "search reads as the person bound it: {:?}",
            guide.groups
        );
        assert!(
            !chords.contains(&binding(&[KeyboardModifier::System], "space")),
            "the default it left behind is gone: {:?}",
            guide.groups
        );
    }

    phase the_guide_is_drawn_over_the_display_in_focus_and_leaves_it_clean;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = docked();
        assert_eq!(displays(&session).len(), 2, "the shell tells both apart");
        focus(&mut session, 1);
        let centre = (WIDTH / 2, HEIGHT / 2);
        let before_left = shot(&mut session, "HEADLESS-1");
        let before_right = shot(&mut session, "HEADLESS-2");

        tap(&mut session, KEY_F1);
        until(&mut session, up);
        until(&mut session, |session| drawn(session).is_some_and(|(x, ..)| x >= f64::from(WIDTH)));
        let after_left = shot(&mut session, "HEADLESS-1");
        let after_right = shot(&mut session, "HEADLESS-2");
        assert_ne!(
            pixel(&after_right, centre.0, centre.1),
            pixel(&before_right, centre.0, centre.1),
            "the guide is drawn on the display in focus"
        );
        assert_eq!(
            pixel(&after_left, centre.0, centre.1),
            pixel(&before_left, centre.0, centre.1),
            "and nothing of it reaches the other display"
        );

        tap(&mut session, KEY_F1);
        until(&mut session, |session| !up(session));
        until(&mut session, |session| drawn(session).is_none());
        let closed = shot(&mut session, "HEADLESS-2");
        assert_eq!(
            pixel(&closed, centre.0, centre.1),
            pixel(&before_right, centre.0, centre.1),
            "the display is as it was once the guide is gone"
        );
    }

    phase the_desktop_help_chord_shows_the_same_guide;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = one_display();

        chord(&mut session, &[KEY_LEFT_META, KEY_LEFT_SHIFT, KEY_SLASH]);
        until(&mut session, up);
        assert!(drawn(&session).is_some(), "the shell draws it");
        chord(&mut session, &[KEY_LEFT_META, KEY_LEFT_SHIFT, KEY_SLASH]);
        until(&mut session, |session| !up(session));
        assert!(!up(&session));
    }
}

/// The guide's Done, pressed as a person's assistive tool presses it: the dialog's primary
/// button.
fn done(session: &mut Session) {
    let (place, node) = session
        .a11y_windows()
        .into_iter()
        .find_map(|(place, _, tree)| {
            tree.nodes
                .iter()
                .find(|(_, node)| node.label() == Some("Done"))
                .map(|(id, _)| (place, *id))
        })
        .expect("the guide shows its Done while it is up");
    assert!(session.a11y_perform(place, node, &tilo_ui_base::a11y::Action::Activate));
    session.step(Duration::from_millis(1)).expect("step");
}

/// The chords the person presses for a shortcut of their own.
const MINE: &[u32] = &[KEY_LEFT_CTRL, KEY_LEFT_ALT, KEY_K];

#[test]
fn a_navigation_shortcut_takes_the_chord_pressed_for_it_in_the_guide() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _turn = take_turns();
    let mut session = one_display();
    let first = open_a_workspace(&mut session);
    assert_ne!(workspace(&session), first, "the person is in the new one");

    rebind(&mut session, "previous-workspace", MINE);
    let guide = guide(&session);
    assert_eq!(
        pair(&guide, "previous-workspace").previous.keys(),
        binding(&[KeyboardModifier::Control, KeyboardModifier::Alt], "k"),
        "the row reads the keys just pressed"
    );
    assert!(
        pair(&guide, "previous-workspace").changed,
        "and differs from its default"
    );
    assert_eq!(guide.refused, None, "nothing was refused");
    assert!(
        up(&session),
        "changing a shortcut leaves the guide up to change another"
    );

    // The chord answers at once, once the guide is out of its way.
    tap(&mut session, KEY_F1);
    until(&mut session, |session| !up(session));
    chord(&mut session, MINE);
    until(&mut session, |session| workspace(session) == first);

    // And the setting keeps it for the sessions to come.
    let kept = ShortcutConfig::load();
    assert_eq!(
        kept.bindings.get(&ShortcutAction::PreviousWorkspace),
        KeyChord::parse("Ctrl+Alt+K").ok().as_ref(),
        "the settings hold the chord the guide took"
    );
    let mut next = session_with(
        SessionConfig::load(),
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
    );
    let first = open_a_workspace(&mut next);
    chord(&mut next, MINE);
    until(&mut next, |session| workspace(session) == first);
}

#[test]
fn a_chord_another_shortcut_holds_is_refused_by_its_name() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = one_display();

    tap(&mut session, KEY_F1);
    until(&mut session, up);
    listen_for(&mut session, "previous-workspace");

    // Super+Up maximizes by default, so it is no shortcut to change here.
    chord(&mut session, &[KEY_LEFT_META, KEY_UP]);
    until(&mut session, |session| guide(session).refused.is_some());
    let guide_now = guide(&session);
    let named = "Maximize window";
    let message = guide_now.refused.clone().expect("the refusal is said");
    assert!(
        message.contains(named),
        "the shortcut in the way: {message}"
    );
    assert_eq!(
        guide_now.listening.as_deref(),
        Some("previous-workspace"),
        "the guide keeps waiting for the new keys"
    );
    assert_eq!(
        pair(&guide_now, "previous-workspace").previous.keys(),
        binding(&[KeyboardModifier::System], "pageup"),
        "nothing changed"
    );

    tap(&mut session, KEY_ESCAPE);
    until(&mut session, |session| guide(session).listening.is_none());
    assert_eq!(
        guide(&session).refused,
        None,
        "Escape takes the refusal back"
    );
    assert!(up(&session), "and leaves the guide up");
}

#[test]
fn a_printable_key_alone_is_refused_for_what_it_would_break() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = one_display();

    tap(&mut session, KEY_F1);
    until(&mut session, up);
    listen_for(&mut session, "previous-workspace");

    tap(&mut session, KEY_K);
    until(&mut session, |session| guide(session).refused.is_some());
    assert_eq!(
        guide(&session).refused,
        Some("Add Super, Ctrl, Alt or Shift to printable keys.".to_owned()),
        "a bare key would run instead of typing"
    );
    assert_eq!(
        guide(&session).listening.as_deref(),
        Some("previous-workspace"),
        "the guide keeps waiting"
    );
    assert_eq!(
        pair(&guide(&session), "previous-workspace").previous.keys(),
        binding(&[KeyboardModifier::System], "pageup"),
        "nothing changed"
    );
}

#[test]
fn a_changed_pair_goes_back_to_its_defaults_from_the_guide() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _turn = take_turns();
    let mut session = one_display();
    let first = open_a_workspace(&mut session);

    rebind(&mut session, "previous-workspace", MINE);
    assert!(pair(&guide(&session), "previous-workspace").changed);

    // The row offers Reset once it differs, and pressing it puts the pair back the way it was.
    reset_pair(&mut session, "previous-workspace");
    assert!(up(&session), "the guide stays up over the reset");
    let guide_now = guide(&session);
    assert_eq!(
        pair(&guide_now, "previous-workspace").previous.keys(),
        binding(&[KeyboardModifier::System], "pageup"),
        "the default chord is back"
    );
    assert_eq!(guide_now.listening, None);

    let kept = ShortcutConfig::load();
    assert_eq!(
        kept.bindings.get(&ShortcutAction::PreviousWorkspace),
        ShortcutConfig::default()
            .bindings
            .get(&ShortcutAction::PreviousWorkspace),
        "and the settings keep the default too"
    );

    tap(&mut session, KEY_F1);
    until(&mut session, |session| !up(session));
    chord(&mut session, &[KEY_LEFT_META, KEY_PAGEUP]);
    until(&mut session, |session| workspace(session) == first);
}

#[test]
fn the_guide_holds_the_desktops_chords_back_while_it_is_up() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = one_display();
    let first = open_a_workspace(&mut session);
    let second = workspace(&session);
    assert_ne!(second, first);

    tap(&mut session, KEY_F1);
    until(&mut session, up);
    chord(&mut session, &[KEY_LEFT_META, KEY_PAGEUP]);
    chord(&mut session, &[KEY_LEFT_META, KEY_SPACE]);
    session.step(Duration::from_millis(1)).expect("step");
    assert_eq!(
        workspace(&session),
        second,
        "the chord that changes workspaces waits until the guide is gone"
    );
    assert!(
        !launcher_up(&session),
        "and the launcher does not open behind the guide"
    );
    assert!(up(&session), "the guide is still up");

    tap(&mut session, KEY_F1);
    until(&mut session, |session| !up(session));
    chord(&mut session, &[KEY_LEFT_META, KEY_PAGEUP]);
    until(&mut session, |session| workspace(session) == first);
    chord(&mut session, &[KEY_LEFT_META, KEY_SPACE]);
    until(&mut session, launcher_up);
}

#[test]
fn a_touched_screen_shows_its_gestures_in_the_guide() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = one_display();
    tap(&mut session, KEY_F1);
    until(&mut session, up);
    assert!(
        guide(&session).touch.is_none(),
        "a machine nobody touched has no gestures to show"
    );
    tap(&mut session, KEY_F1);
    until(&mut session, |session| !up(session));

    // A finger on the glass says the machine can be touched.
    for event in [
        InputEvent::TouchDown {
            slot: 0,
            x: 40.0,
            y: 40.0,
        },
        InputEvent::TouchFrame,
        InputEvent::TouchUp { slot: 0 },
        InputEvent::TouchFrame,
    ] {
        session.compositor().input(event).expect("the touch");
        session.step(Duration::from_millis(1)).expect("step");
    }
    tap(&mut session, KEY_F1);
    until(&mut session, up);
    let touch = guide(&session).touch.expect("the guide shows the gestures");
    assert_eq!(
        touch.intro,
        "Three fingers move along windows and between strips; four fingers switch workspaces."
    );
    let rows: Vec<(&str, &str, i64)> = touch
        .rows
        .iter()
        .map(|row| (row.label.as_str(), row.gesture.as_str(), row.fingers))
        .collect();
    assert_eq!(
        rows,
        [
            ("Focus next window", "swipe_left", 3),
            ("Focus previous window", "swipe_right", 3),
            ("Strip above", "swipe_up", 3),
            ("Strip below", "swipe_down", 3),
            ("Previous workspace", "swipe_up", 4),
            ("Next workspace", "swipe_down", 4),
            ("Open overview", "pinch_in", 1),
            ("Close overview", "pinch_out", 1),
        ]
    );
    until(&mut session, |session| {
        shows(session, "Open overview") && shows(session, "Close overview")
    });
}

#[test]
fn a_hosted_session_names_the_keys_its_host_keeps_and_shows_the_others() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut owned = one_display();
    tap(&mut owned, KEY_F1);
    until(&mut owned, up);
    let own = guide(&owned);
    assert!(
        own.host.is_none(),
        "a session that owns its machine keeps every key"
    );
    drop(owned);

    let mut hosted = crate::common::headless_on(
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
        Options {
            collab: false,
            machine: tilo_session::Machine::Window,
            services: vec![Box::new(settings_sections::service::SettingsService::new())],
            ..Options::default()
        },
    );
    until(&mut hosted, |session| workspace(session).is_some());
    tap(&mut hosted, KEY_F1);
    until(&mut hosted, up);
    let guide = guide(&hosted);
    let host = guide
        .host
        .clone()
        .expect("a session in another desktop's window names its host");
    assert_eq!(host.host, "desktop");
    assert_eq!(host.keys, ["Super"], "the desktop around it keeps Super");
    assert!(
        host.note.contains("keeps Super"),
        "the note says why Super does nothing here: {}",
        host.note
    );
    until(&mut hosted, |session| shows(session, "keeps Super"));

    // Where Super is kept and a row has another chord, the other one is what the guide shows.
    let held = |keys: &Keys| keys.keys.iter().any(|key| key == "Super");
    let rows = |guide: &Guide| -> Vec<Row> {
        guide
            .groups
            .iter()
            .flat_map(|group| group.rows.clone())
            .collect()
    };
    let hosted_rows = rows(&guide);
    let mixed: Vec<Row> = rows(&own)
        .into_iter()
        .filter(|row| row.keys.iter().any(held) && row.keys.iter().any(|keys| !held(keys)))
        .collect();
    assert!(
        !mixed.is_empty(),
        "some essential answers to Super and to another chord: {:?}",
        own.groups
    );
    for row in mixed {
        let shown = hosted_rows
            .iter()
            .find(|hosted| hosted.label == row.label)
            .expect("the row is still in the guide");
        let others: Vec<&Vec<String>> = row
            .keys
            .iter()
            .filter(|keys| !held(keys))
            .map(|keys| &keys.keys)
            .collect();
        let showing: Vec<&Vec<String>> = shown.keys.iter().map(|keys| &keys.keys).collect();
        assert_eq!(
            showing, others,
            "{} shows the chords that reach it",
            row.label
        );
    }
}
