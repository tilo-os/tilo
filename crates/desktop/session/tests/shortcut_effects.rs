//! The shortcuts of the one table on a real session: the chords the session answers open the
//! surface each names, and the chords the shell answers move its windows — pressed as a person
//! presses them, through the keyboard the compositor gives the session.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::float_cmp,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::time::Duration;

use tilo_compositor::{InputEvent, OutputConfig};
use tilo_session_core::surface::Scroll;
/// The platform search the shell opens on its chord.
const HOST_SEARCH: &str = "tilo.host:search";
use crate::common::tree::window;
use tilo_desktop_model::{
    AppKind, Layout, Strip, StripId, TileContent, WindowGroup, WindowWidth, Workspace, WorkspaceId,
};
use tilo_session::{Options, Session, SessionConfig};
use tilo_session_core::desktop::verbs::{CHROME_RESOURCE, SEARCH_RESOURCE};
use ui::shortcut_table::{KeyChord, ShortcutAction, ShortcutConfig, ShortcutHome};

/// One display's refresh: how often the session asks its clients for their next frame.
const REFRESH: Duration = Duration::from_millis(16);

/// What a key sends, evdev codes.
const KEY_ESCAPE: u32 = 1;
const KEY_8: u32 = 9;
const KEY_MINUS: u32 = 12;
const KEY_EQUAL: u32 = 13;
const KEY_E: u32 = 18;
const KEY_TAB: u32 = 15;
const KEY_ENTER: u32 = 28;
const KEY_Q: u32 = 16;
const KEY_W: u32 = 17;
const KEY_R: u32 = 19;
const KEY_A: u32 = 30;
const KEY_D: u32 = 32;
const KEY_F: u32 = 33;
const KEY_L: u32 = 38;
const KEY_C: u32 = 46;
const KEY_V: u32 = 47;
const KEY_SLASH: u32 = 53;
const KEY_SPACE: u32 = 57;
const KEY_F4: u32 = 62;
const KEY_F10: u32 = 68;
const KEY_DELETE: u32 = 111;
const KEY_LEFT_CTRL: u32 = 29;
const KEY_LEFT_SHIFT: u32 = 42;
const KEY_LEFT_ALT: u32 = 56;
const KEY_LEFT_META: u32 = 125;

/// The shell the session starts on: one strip of two windows, the first with two tabs.
fn layout_tree() -> Layout {
    let first = WindowGroup {
        id: 3,
        active_tab: 20,
        tabs: vec![
            window(20, "Notes", "so.tilo.notes"),
            window(21, "Mail", "so.tilo.mail"),
        ],
        width: WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    };
    let second = WindowGroup {
        id: 4,
        active_tab: 30,
        tabs: vec![window(30, "Chat", "so.tilo.chat")],
        width: WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    };
    let mut workspace = Workspace::new(WorkspaceId::from_u128(1), "Work");
    workspace.strips = vec![Strip {
        id: StripId(2),
        name: "Main".into(),
        window_groups: vec![first, second],
    }];
    let mut tree = Layout {
        active: workspace.id(),
        workspaces: vec![workspace],
        ..Default::default()
    };
    tree.active_strip
        .insert(WorkspaceId::from_u128(1), StripId(2));
    tree.active_group.insert(StripId(2), 3);
    tree
}

fn session_with(tree: Layout) -> Session {
    session_with_config(tree, SessionConfig::default())
}

fn session_with_config(tree: Layout, config: SessionConfig) -> Session {
    let mut session = crate::common::headless_on(
        &[OutputConfig::new("HEADLESS-1", 1280, 800)],
        Options {
            collab: false,
            config,
            ..Options::default()
        },
    );
    session.handle().replace_tree(tree);
    session.step(REFRESH).expect("a turn of the session");
    session
}

fn key(session: &mut Session, keycode: u32, pressed: bool) {
    session
        .compositor()
        .input(InputEvent::Key { keycode, pressed })
        .expect("the key");
    session.step(REFRESH).expect("step");
}

/// The keycode a default chord's key sends.
fn keycode(name: &str) -> u32 {
    match name {
        "space" => KEY_SPACE,
        "enter" => KEY_ENTER,
        "e" => KEY_E,
        "tab" => KEY_TAB,
        "l" => KEY_L,
        "q" => KEY_Q,
        "w" => KEY_W,
        "r" => KEY_R,
        "a" => KEY_A,
        "c" => KEY_C,
        "v" => KEY_V,
        "f" => KEY_F,
        "d" => KEY_D,
        "/" => KEY_SLASH,
        "-" => KEY_MINUS,
        "=" => KEY_EQUAL,
        "8" => KEY_8,
        "f4" => KEY_F4,
        "f10" => KEY_F10,
        "delete" => KEY_DELETE,
        "escape" => KEY_ESCAPE,
        other => panic!("no keycode for {other}"),
    }
}

/// The modifier keycodes a chord names.
fn modifier_keys(chord: &KeyChord) -> Vec<u32> {
    chord
        .modifiers
        .iter()
        .map(|name| match name.as_str() {
            "Super" => KEY_LEFT_META,
            "Ctrl" => KEY_LEFT_CTRL,
            "Alt" => KEY_LEFT_ALT,
            "Shift" => KEY_LEFT_SHIFT,
            other => panic!("no keycode for {other}"),
        })
        .collect()
}

/// Press the chord the person's table binds `action` to, as a person does: the modifiers held, the
/// key tapped, the modifiers let go.
fn press(session: &mut Session, action: ShortcutAction) {
    let chord = ShortcutConfig::default()
        .bindings
        .get(&action)
        .unwrap_or_else(|| panic!("{action:?} is bound"))
        .clone();
    press_chord(session, &chord);
}

/// Press `chord` as a person does, through the keyboard the compositor gives the session.
fn press_chord(session: &mut Session, chord: &KeyChord) {
    let held = modifier_keys(chord);
    for keycode in &held {
        key(session, *keycode, true);
    }
    let pressed = keycode(&chord.key);
    key(session, pressed, true);
    key(session, pressed, false);
    for keycode in held.iter().rev() {
        key(session, *keycode, false);
    }
}

/// Step the session until `done` holds.
#[track_caller]
fn until(session: &mut Session, what: &str, mut done: impl FnMut(&mut Session) -> bool) {
    for _ in 0..120 {
        if done(session) {
            return;
        }
        session.step(REFRESH).expect("a turn of the session");
    }
    panic!(
        "{what} never happened; the stack says {:?}; the shell's refusals: {:?}",
        session.read("desktop:overlays"),
        session.shell_refusals()
    );
}

/// Whether the shell publishes the resource `id` now: the open search, say.
fn published(session: &Session, id: &str) -> bool {
    fn find(resources: &[tilo_actions::ResourceSpec], id: &str) -> bool {
        resources
            .iter()
            .any(|resource| resource.id.as_str() == id || find(&resource.children, id))
    }
    find(&session.resources(), id)
}

/// What the session shows of the search it opened.
fn searching(session: &Session) -> bool {
    published(session, HOST_SEARCH)
}

/// Whether the shell's own search is open: it publishes it while it is, and the host search API
/// (`tilo.host:search`) is published whenever the search app is there at all.
fn search_open(session: &Session) -> bool {
    published(session, SEARCH_RESOURCE)
}

/// Whether the window in front's menu is up: the shell draws its rows while it is.
fn window_menu_up(session: &Session) -> bool {
    session.shell_control("Close this window").is_some()
}

/// The tabs each window of the layout holds, by the window's group, in order: what choosing a
/// menu row closed shows.
fn windows(session: &Session) -> Vec<Vec<String>> {
    session.handle().read(|tree| {
        tree.workspaces
            .iter()
            .flat_map(|workspace| &workspace.strips)
            .flat_map(|strip| &strip.window_groups)
            .map(|group| group.tabs.iter().map(|tab| tab.id.to_string()).collect())
            .collect()
    })
}

/// Type `text` as the keyboard attached to the state types it.
fn type_at_the_seat(session: &mut Session, text: &str) {
    for ch in text.chars() {
        assert!(
            session.compositor().type_char(ch).expect("input"),
            "the state's layout types {ch:?}"
        );
        for _ in 0..2 {
            session.step(Duration::from_millis(12)).expect("step");
        }
    }
    for _ in 0..20 {
        session.step(REFRESH).expect("a turn of the session");
    }
}

fn guide_up(session: &Session) -> bool {
    session
        .read("desktop:shortcut-guide")
        .is_some_and(|guide| guide["open"] == true)
}

/// Every app the shell shows a window of, or holds a window for while its app arrives.
fn apps(session: &Session) -> Vec<String> {
    session.handle().read(|tree| {
        tree.workspaces
            .iter()
            .flat_map(|workspace| &workspace.strips)
            .flat_map(|strip| &strip.window_groups)
            .flat_map(|group| &group.tabs)
            .filter_map(|tab| match &tab.tile {
                TileContent::LocalApp { app_id, .. } => Some(app_id.clone()),
                TileContent::AppPlaceholder {
                    kind: AppKind::Other(app),
                    ..
                } => Some(app.clone()),
                _ => None,
            })
            .collect()
    })
}

/// Every shortcut of the session's side opens or starts what it names: the search, the window in
/// front's menu, the guide, quick settings and its pages, a conversation, and the magnifier's zoom.
#[test]
fn the_session_answers_every_shortcut_of_its_side() {
    for action in ShortcutAction::ALL
        .into_iter()
        .filter(|action| action.home() == ShortcutHome::Session)
    {
        // The ones the session carries out through a service or a surface
        // this run has none of (the power menu needs the power service, the
        // lock screen a lock surface, dictation a voice, the next input
        // source a second keyboard layout) are those services' to prove;
        // each was handed on whole, which the shell's own test does.
        if matches!(
            action,
            ShortcutAction::PowerMenu
                | ShortcutAction::Lock
                | ShortcutAction::NextInputSource
                | ShortcutAction::DictationToggle
                | ShortcutAction::DictationFinish
                | ShortcutAction::DictationCancel
        ) {
            continue;
        }
        let mut session = session_with(layout_tree());
        // Zooming out from the magnifier's off has nothing to zoom out of: the chord that turned it
        // on gives it something.
        if action == ShortcutAction::MagnifierZoomOut {
            press(&mut session, ShortcutAction::ToggleMagnifier);
        }
        let zoom = session.compositor().zoom();
        press(&mut session, action);
        match action {
            ShortcutAction::Search => {
                until(&mut session, "the search", |session| searching(session));
            }
            ShortcutAction::TabMenu => until(&mut session, "the window menu", |session| {
                window_menu_up(session)
            }),
            ShortcutAction::ShortcutHelp => {
                until(&mut session, "the guide", |session| guide_up(session));
            }
            ShortcutAction::QuickSettings | ShortcutAction::ClipboardHistory => {
                until(&mut session, "quick settings", |session| {
                    session.quick_settings_open()
                });
            }
            // The bell opens the one list of notifications: the centre over the shell, not a page of
            // quick settings.
            ShortcutAction::Notifications => {
                until(&mut session, "the notification centre", |session| {
                    session
                        .accessible_labels()
                        .iter()
                        .any(|label| label == "Retained notifications")
                });
            }
            // Asking an agent, saying something to the people here and reporting a problem all
            // send from the window in front; a shell with none leaves the gesture to Chat, which a
            // send with nothing to be about has always opened (`session/send_key.rs` asks a window
            // in front for its box).
            ShortcutAction::AskAgent
            | ShortcutAction::SaySomething
            | ShortcutAction::ReportProblem => {
                until(&mut session, "a conversation", |session| {
                    apps(session).iter().any(|app| app == "so.tilo.chat")
                });
            }
            ShortcutAction::ToggleMagnifier => {
                until(&mut session, "the magnifier", |session| {
                    session.compositor().zoom() != zoom
                });
            }
            ShortcutAction::MagnifierZoomIn => {
                until(&mut session, "the magnifier's zoom", |session| {
                    session.compositor().zoom() > zoom
                });
            }
            ShortcutAction::MagnifierZoomOut => {
                until(&mut session, "the magnifier's zoom", |session| {
                    session.compositor().zoom() < zoom
                });
            }
            other => panic!("{other:?} is the session's and has no proof here"),
        }
    }
}

tilo_test_env::scenario! {
    fn the_session_answers_its_shortcuts;

    phase super_v_puts_the_quick_settings_up_in_the_pass_it_is_pressed_in;
    // The quick settings Super+V asks for are up in the pass the key is pressed in: no frame goes
    // by with the key answered and the panel still down.
    {
            let mut session = session_with(layout_tree());
        key(&mut session, KEY_LEFT_META, true);
        session
            .compositor()
            .input(InputEvent::Key {
                keycode: KEY_V,
                pressed: true,
            })
            .expect("the key");
        session.step(REFRESH).expect("a pass");
        assert!(
            session.quick_settings_open(),
            "the pass that ran Super+V put the panel up"
        );
    }

    phase a_pointer_action_between_supers_press_and_release_opens_no_search;
    // A pointer action between Super's press and its release is no tap: the person was using the
    // pointer, not reaching for the search.
    {
            let mut session = session_with(layout_tree());
        key(&mut session, KEY_LEFT_META, true);
        session
            .compositor()
            .input(InputEvent::PointerMotion { x: 640.0, y: 500.0 })
            .expect("the pointer");
        session
            .compositor()
            .input(InputEvent::PointerAxis(Scroll::Notches(0.0, -1.0)))
            .expect("the wheel");
        key(&mut session, KEY_LEFT_META, false);
        for _ in 0..10 {
            session.step(REFRESH).expect("a turn of the session");
        }
        assert!(!search_open(&session), "Super and a wheel are no tap");
    }
}

/// Tapping Super alone opens search: a press and a release with nothing between, well inside the
/// hold's threshold. A chord with it does not: the second key makes Super that chord's modifier,
/// so Super+W closes the window in front and opens no search.
#[test]
fn a_tap_of_super_alone_opens_search_and_a_chord_does_not() {
    let mut session = session_with(layout_tree());
    // A tap is a press and a release with nothing between, offered before the loop takes a frame:
    // the hold it is told apart from is measured on the clock, so a slow frame between the two
    // would make the tap a hold.
    for pressed in [true, false] {
        session
            .compositor()
            .input(InputEvent::Key {
                keycode: KEY_LEFT_META,
                pressed,
            })
            .expect("the key");
    }
    session.step(REFRESH).expect("a turn of the session");
    until(&mut session, "the search", |session| search_open(session));

    // Super+W: the chord of the second key, not a tap of Super.
    let mut session = session_with(layout_tree());
    key(&mut session, KEY_LEFT_META, true);
    key(&mut session, KEY_W, true);
    key(&mut session, KEY_W, false);
    key(&mut session, KEY_LEFT_META, false);
    until(&mut session, "the window closed", |session| {
        session
            .handle()
            .read(|tree| tree.workspaces[0].strips[0].window_groups[0].tabs.len() == 1)
    });
    for _ in 0..10 {
        session.step(REFRESH).expect("a turn of the session");
    }
    assert!(
        !search_open(&session),
        "Super+W is a chord of Super's, not a tap of it"
    );
}

/// Holding Super alone shows the keys it reaches, from the table the guide explains, and letting
/// it go takes them away again. They are a glance, not the guide: nothing opens, nothing takes the
/// focus, and a chord pressed while they show runs and takes them away.
#[test]
fn holding_super_shows_the_keys_and_letting_go_takes_them_away() {
    let mut session = session_with(layout_tree());
    let focused = session
        .compositor()
        .focused_window()
        .map(|window| window.id);
    key(&mut session, KEY_LEFT_META, true);
    until(&mut session, "the keys", |session| {
        session.super_peek().is_up()
    });
    let groups = session.super_peek().groups().expect("the keys while up");
    let search = groups
        .iter()
        .flat_map(|(_, hints)| hints)
        .find(|hint| {
            hint.keys.len() == 1 && hint.keys[0] == tilo_ui_base::keycaps::active().key("space")
        })
        .expect("Super+Space is search, as the table binds it");
    assert!(
        !search.label.is_empty(),
        "each key says what it does: {search:?}"
    );
    assert!(
        groups.iter().flat_map(|(_, hints)| hints).all(|hint| !hint
            .keys
            .iter()
            .any(|key| key == &tilo_ui_base::keycaps::active().token("Super"))),
        "Super is held already, so no row asks for it again"
    );
    assert!(!guide_up(&session), "a hold is no guide: nothing opens");
    assert_eq!(
        session
            .compositor()
            .focused_window()
            .map(|window| window.id),
        focused,
        "the keys take no focus"
    );
    key(&mut session, KEY_LEFT_META, false);
    until(&mut session, "the keys gone", |session| {
        !session.super_peek().is_up()
    });

    // Held again, the keys go with the chord the person presses while holding: the window in
    // front closes.
    key(&mut session, KEY_LEFT_META, true);
    until(&mut session, "the keys", |session| {
        session.super_peek().is_up()
    });
    key(&mut session, KEY_W, true);
    key(&mut session, KEY_W, false);
    until(&mut session, "the keys gone with the chord", |session| {
        !session.super_peek().is_up()
    });
    until(&mut session, "the window closed", |session| {
        session
            .handle()
            .read(|tree| tree.workspaces[0].strips[0].window_groups[0].tabs.len() == 1)
    });
    key(&mut session, KEY_LEFT_META, false);
}

/// The resource `id` the session publishes, children searched too.
fn resource(session: &Session, id: &str) -> Option<tilo_actions::ResourceSpec> {
    fn find(
        resources: &[tilo_actions::ResourceSpec],
        id: &str,
    ) -> Option<tilo_actions::ResourceSpec> {
        resources.iter().find_map(|resource| {
            if resource.id.as_str() == id {
                Some(resource.clone())
            } else {
                find(&resource.children, id)
            }
        })
    }
    find(&session.resources(), id)
}

/// The chord the shell's chrome publishes beside the action `verb` : the text the search paints at
/// the row's end.
fn search_chord(session: &Session, verb: &str) -> Option<String> {
    resource(session, CHROME_RESOURCE)?
        .actions
        .iter()
        .find(|action| action.id == verb)?
        .state
        .shortcut
        .clone()
}

/// The labels of the rows the open search shows.
fn search_rows(session: &Session) -> Vec<String> {
    resource(session, SEARCH_RESOURCE)
        .map(|search| search.children.into_iter().map(|row| row.label).collect())
        .unwrap_or_default()
}

/// Step the session until the search shows a row called `title` .
#[track_caller]
fn until_a_row(session: &mut Session, title: &str) {
    for _ in 0..120 {
        if search_rows(session)
            .iter()
            .any(|row| row.starts_with(title))
        {
            return;
        }
        session.step(REFRESH).expect("a turn of the session");
    }
    panic!("no row {title:?} among {:?}", search_rows(session));
}

/// Super+F10 opens the menu of the window in front through the control its bar carries: the same
/// action a press on that control runs. Its rows are offered, Escape closes it without choosing,
/// and it is the front window's own menu that opened.
#[test]
fn the_tab_menu_chord_opens_the_front_windows_menu() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session_with(layout_tree());
    until(&mut session, "the shell laid out", |session| {
        session.shell_control("This window").is_some()
    });
    let before = windows(&session);

    press(&mut session, ShortcutAction::TabMenu);
    until(&mut session, "the window menu", |session| {
        window_menu_up(session)
    });
    for row in [
        "Full screen",
        "Fill the strip",
        "Half the strip",
        "Every window the same",
        "Wider",
        "Narrower",
        "Close this window",
    ] {
        assert!(
            session.shell_control(row).is_some(),
            "the menu offers {row}: {:?}",
            session.accessible_labels()
        );
    }

    // Escape closes it without choosing: no window went.
    key(&mut session, KEY_ESCAPE, true);
    key(&mut session, KEY_ESCAPE, false);
    until(&mut session, "the menu closed on Escape", |session| {
        !window_menu_up(session)
    });
    assert_eq!(windows(&session), before, "nothing the menu offered ran");

    // The menu is the front window's: its Close row takes that window and both its tabs, and
    // leaves the window behind it standing.
    press(&mut session, ShortcutAction::TabMenu);
    until(&mut session, "the window menu again", |session| {
        window_menu_up(session)
    });
    crate::common::press(&mut session, "Close this window");
    until(&mut session, "the front window to go", |session| {
        windows(session) == [vec!["30".to_owned()]]
    });
}

/// A window's menu belongs to its window: one still up when the window goes goes with it, rather
/// than over the shell with nothing to say and holding what the person presses, and the next
/// window's menu opens as it always does.
#[test]
fn the_window_menu_closes_with_the_window_it_belongs_to() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session_with(layout_tree());
    until(&mut session, "the shell laid out", |session| {
        session.shell_control("This window").is_some()
    });
    press(&mut session, ShortcutAction::TabMenu);
    until(&mut session, "the window menu", |session| {
        window_menu_up(session)
    });

    // The window in front goes while its menu stands up: the menu is left behind holding a
    // window that is gone.
    session
        .handle()
        .choose_window_menu(20, "window-close-window", None)
        .expect("the window closes");
    until(
        &mut session,
        "the menu to close with its window",
        |session| !window_menu_up(session),
    );

    // And the menu is a menu again for the window in front now.
    press(&mut session, ShortcutAction::TabMenu);
    until(&mut session, "the next window's menu", |session| {
        window_menu_up(session)
    });
}

/// The search a person opens lists the actions a shortcut runs with the chord the one table binds
/// it to, which the row paints in the keyboard's legends.
/// The shell publishes that chord beside each action it offers a search, and the context menu and
/// the search paint the text it publishes: rebinding reaches it as it reaches the menus, which the
/// shell's own test follows.
#[test]
fn the_search_shows_the_chord_beside_the_action() {
    let mut session = session_with(layout_tree());
    let chord = ShortcutConfig::default()
        .bindings
        .get(&ShortcutAction::ReopenClosedTab)
        .expect("bound")
        .display();
    assert_eq!(
        search_chord(&session, "reopen-closed").as_deref(),
        Some(chord.as_str()),
        "the action the search offers carries the chord the table binds"
    );
    press(&mut session, ShortcutAction::Search);
    until(&mut session, "the search", |session| searching(session));
    type_at_the_seat(&mut session, "reopen");
    until_a_row(&mut session, "Reopen the closed window");
    crate::common::shot(&mut session, "search");
}

/// A person presses Super+Space and types the word in one motion: the letters arrive before the
/// launcher is drawn a turn later, wait for its field, and the field holds the whole word — none
/// of it reaches the window the palette stands over.
#[test]
fn keys_typed_with_the_search_chord_reach_its_field() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session_with(layout_tree());
    until(&mut session, "the shell laid out", |session| {
        session.shell_control("This window").is_some()
    });
    let chord = ShortcutConfig::default()
        .bindings
        .get(&ShortcutAction::Search)
        .expect("search is bound")
        .clone();
    // One breath: the chord and the word, with no turn between them.
    let held = modifier_keys(&chord);
    for keycode in &held {
        inject(&mut session, *keycode, true);
    }
    let pressed = keycode(&chord.key);
    inject(&mut session, pressed, true);
    inject(&mut session, pressed, false);
    for keycode in held.iter().rev() {
        inject(&mut session, *keycode, false);
    }
    for letter in "notes".chars() {
        assert!(
            session.compositor().type_char(letter).expect("input"),
            "the state's layout types {letter:?}"
        );
    }
    until(&mut session, "the search holds the whole word", |session| {
        search_open(session) && session.handle().search_rows().0 == "notes"
    });
}

/// A key through the keyboard the compositor gives the session, without a turn after it: what a
/// person types in the same breath as the key before.
fn inject(session: &mut Session, keycode: u32, pressed: bool) {
    session
        .compositor()
        .input(InputEvent::Key { keycode, pressed })
        .expect("the key");
}

/// The chords of the shell's side reach the shell of a real session: the tab in front moves, a tab
/// leaves its window for one of its own, and an app opens where the person is.
#[test]
fn the_shell_answers_its_shortcuts_inside_the_session() {
    let mut session = session_with(layout_tree());
    let in_front = |session: &Session| {
        session
            .handle()
            .snapshot("session", vec![])
            .active
            .and_then(|route| route.tab.parse::<u64>().ok())
    };
    assert_eq!(in_front(&session), Some(20));

    press(&mut session, ShortcutAction::NextTab);
    until(&mut session, "the next tab", |session| {
        in_front(session) == Some(21)
    });
    press(&mut session, ShortcutAction::PreviousTab);
    until(&mut session, "the tab before", |session| {
        in_front(session) == Some(20)
    });

    press(&mut session, ShortcutAction::DetachTab);
    until(&mut session, "the split", |session| {
        session
            .handle()
            .read(|tree| tree.workspaces[0].strips[0].window_groups.len() == 3)
    });

    press(&mut session, ShortcutAction::OpenFiles);
    until(&mut session, "the files app", |session| {
        apps(session)
            .iter()
            .any(|app| app == "so.tilo.file-explorer")
    });
}
