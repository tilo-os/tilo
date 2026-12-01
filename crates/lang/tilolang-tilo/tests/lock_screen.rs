//! The lock screen (`apps/tl/lock`) over the lock the session publishes: it says whose session it
//! is, what the device says about itself and what plays, hands the session what is typed and asks
//! it to unlock, and asks nothing when nothing was typed. Only the session's check lifts a lock:
//! the screen asks, it never decides.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_runtime::{ResourceRef, UiNode, Value, ViewInstance};
use tilolang_tilo::host::Host;

use crate::shell_staged::ada;

const LOCK: &str = "so.tilo.lock";

/// What the screen asked the session for, in order.
#[derive(Clone, Default)]
struct Asked(Rc<RefCell<Vec<Invocation>>>);

impl Invoker for Asked {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        self.0.borrow_mut().push(invocation.clone());
        Invoked::Done(Value::Unit)
    }
}

impl Asked {
    /// The actions asked, by name, with their arguments.
    fn actions(&self) -> Vec<(String, Vec<(String, Value)>)> {
        self.0
            .borrow()
            .iter()
            .filter_map(|call| match call {
                Invocation::Action { name, args, .. } => {
                    Some((name.replace('-', "_"), args.clone()))
                }
                Invocation::Edit { .. } => None,
            })
            .collect()
    }

    fn names(&self) -> Vec<String> {
        self.actions().into_iter().map(|(name, _)| name).collect()
    }
}

/// The lock screen's package and the platform's descriptions it compiles against, built once.
fn built() -> &'static (Vec<tilolang::Compiled>, Vec<tilolang::PackageMeta>) {
    static BUILT: OnceLock<(Vec<tilolang::Compiled>, Vec<tilolang::PackageMeta>)> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/lock");
        let (built, published) =
            tilolang_tilo::platform::compile(&dir, &[], &mut tilolang::SeededEntropy(0))
                .unwrap_or_else(|why| panic!("the lock screen and its scenarios compile: {why}"));
        (
            built.into_iter().map(|package| package.compiled).collect(),
            published,
        )
    })
}

/// The lock screen over the lock its scenario `scenario` stages, and what it asks.
fn screen(scenario: &str) -> (Host, Asked, ViewInstance) {
    let host = Host::new(ada(), || None).unwrap();
    let asked = Asked::default();
    let (built, published) = built();
    for meta in published {
        host.runtime()
            .load_foreign(meta.clone())
            .unwrap_or_else(|why| panic!("{}: {why}", meta.app));
    }
    for compiled in built {
        host.load_compiled(compiled)
            .unwrap_or_else(|why| panic!("{}: {why}", compiled.meta.app));
    }
    host.runtime().set_foreign_invoker(asked.clone());
    let meta = host.package(LOCK).unwrap().meta;
    let stage = meta
        .scenarios
        .iter()
        .find(|staged| staged.name == scenario)
        .unwrap_or_else(|| panic!("the lock screen stages {scenario:?}"))
        .action
        .clone();
    host.runtime()
        .invoke_action(&ada(), (stage.as_str(), vec![]))
        .unwrap();
    // The lock the device publishes, where the scenario staged it.
    let lock = ResourceRef::parse_id("lock", "so.tilo.device#Lock").expect("a resource id");
    let view = meta
        .views
        .iter()
        .find(|view| view.name == "lock")
        .expect("the lock screen's view")
        .id
        .clone();
    let instance = host
        .runtime()
        .open_view(&ada(), &view, vec![Value::resource(&lock)])
        .unwrap();
    asked.0.borrow_mut().clear();
    (host, asked, instance)
}

/// Stage the lock where `scenario` stages it, under a screen already open over it: the session's
/// own change of the lock, as the screen sees it.
fn restage(host: &Host, scenario: &str) {
    let meta = host.package(LOCK).unwrap().meta;
    let stage = meta
        .scenarios
        .iter()
        .find(|staged| staged.name == scenario)
        .unwrap_or_else(|| panic!("the lock screen stages {scenario:?}"))
        .action
        .clone();
    host.runtime()
        .invoke_action(&ada(), (stage.as_str(), vec![]))
        .unwrap();
}

/// Every text the nodes under `tree` carry.
fn texts(tree: &UiNode) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = vec![tree];
    while let Some(node) = at.pop() {
        out.extend(node.props.values().filter_map(|value| match value {
            Value::Text(text) => Some(text.clone()),
            _ => None,
        }));
        at.extend(node.children.iter());
    }
    out
}

/// Whether the screen says `text` anywhere.
fn says(screen: &ViewInstance, text: &str) -> bool {
    texts(screen.tree()).iter().any(|said| said == text)
}

/// The password field.
fn field(screen: &ViewInstance) -> UiNode {
    screen
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .next()
        .expect("the screen asks for the password")
        .clone()
}

/// The button `label` names.
fn button<'a>(screen: &'a ViewInstance, label: &str) -> Option<&'a UiNode> {
    screen
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .find(|node| node.props.get("label") == Some(&Value::text(label)))
}

/// The chip `label` names: a control a press takes, as the layout switch is.
fn chip<'a>(screen: &'a ViewInstance, label: &str) -> Option<&'a UiNode> {
    screen
        .tree()
        .of_kind("ui.Chip")
        .into_iter()
        .find(|node| node.props.get("label") == Some(&Value::text(label)))
}

/// Whether `node`'s `prop` is true.
fn on(node: &UiNode, prop: &str) -> bool {
    node.props.get(prop) == Some(&Value::Bool(true))
}

tilo_test_env::scenario! {
    fn the_lock_screen_shows_the_lock_and_asks_the_session_to_lift_it;

    phase the_screen_says_the_time_whose_session_it_is_and_what_unlocks_it;
    {
        let (_host, _asked, screen) = screen("plain");
        for said in [
            "10:42",
            "Thursday, 26 November",
            "Ada Lovelace",
            "2 notifications",
            "Home",
            "82%",
        ] {
            assert!(says(&screen, said), "the screen says {said:?}: {:?}", texts(screen.tree()));
        }
        let field = field(&screen);
        assert!(on(&field, "secret"), "the password is never shown");
        assert!(on(&field, "autofocus"), "the field holds the keyboard as the screen comes up");
        assert!(!on(&field, "invalid"), "nothing was refused yet");
        assert!(
            chip(&screen, "US").is_some(),
            "with two layouts the screen offers the next one"
        );
        for power in ["Suspend", "Restart", "Shut down"] {
            assert!(button(&screen, power).is_some(), "the screen offers {power}");
        }
        assert!(
            screen
                .tree()
                .of_kind("ui.Icon")
                .iter()
                .any(|icon| format!("{:?}", icon.props).contains("wifi")),
            "the footer draws the glyph of the connection the session read"
        );
    }

    phase what_is_typed_goes_to_the_session_and_enter_asks_it_to_unlock;
    {
        let (_host, asked, mut screen) = screen("plain");
        let key = field(&screen).key;
        screen.edit(&key, &Value::text("sesame")).unwrap();
        screen
            .fire_with(&key, "changed", Some(&Value::text("sesame")))
            .unwrap();
        screen.poll_patches().unwrap();
        let typed = asked.actions();
        assert_eq!(asked.names(), ["type_password"]);
        assert_eq!(
            typed[0].1.iter().find(|(name, _)| name == "password").map(|(_, value)| value),
            Some(&Value::text("sesame")),
            "the session is handed what the field holds"
        );
        screen
            .fire_with(&key, "submit", Some(&Value::text("sesame")))
            .unwrap();
        screen.poll_patches().unwrap();
        assert_eq!(asked.names(), ["type_password", "unlock"]);
        assert_eq!(
            screen.bound_value(&key),
            Some(Value::text("")),
            "the attempt leaves with the session, so the next one starts clean"
        );
    }

    phase a_refused_password_leaves_the_field_taking_the_next_one;
    // The person mistypes: the session checks, refuses, and the field takes the next try, handing
    // the session what is typed and asking it to unlock again.
    {
        let (host, asked, mut screen) = screen("plain");
        let key = field(&screen).key;
        screen.edit(&key, &Value::text("omega")).unwrap();
        screen
            .fire_with(&key, "changed", Some(&Value::text("omega")))
            .unwrap();
        screen
            .fire_with(&key, "submit", Some(&Value::text("omega")))
            .unwrap();
        screen.poll_patches().unwrap();
        restage(&host, "checking");
        screen.poll_patches().unwrap();
        assert!(
            !on(&field(&screen), "read_only"),
            "the field takes the next try while the check runs: the session holds it until then"
        );
        restage(&host, "refused");
        screen.poll_patches().unwrap();
        assert!(says(&screen, "Wrong password."));
        let again = field(&screen);
        assert!(!on(&again, "read_only"), "a refused field takes the next try");
        asked.0.borrow_mut().clear();
        screen.edit(&again.key, &Value::text("sesame")).unwrap();
        screen
            .fire_with(&again.key, "changed", Some(&Value::text("sesame")))
            .unwrap();
        screen
            .fire_with(&again.key, "submit", Some(&Value::text("sesame")))
            .unwrap();
        screen.poll_patches().unwrap();
        assert_eq!(
            asked.names(),
            ["type_password", "unlock"],
            "the second try reaches the session"
        );
    }

    phase an_empty_field_has_nothing_to_hand_over;
    {
        let (_host, asked, mut screen) = screen("plain");
        let key = field(&screen).key;
        screen.fire_with(&key, "submit", Some(&Value::text(""))).unwrap();
        screen.poll_patches().unwrap();
        assert!(asked.names().is_empty(), "nothing typed, nothing asked: {:?}", asked.names());
    }

    phase a_refused_password_says_why_and_marks_the_field;
    {
        let (_host, _asked, screen) = screen("refused");
        assert!(says(&screen, "Wrong password."));
        assert!(on(&field(&screen), "invalid"));
    }

    phase the_field_takes_typing_while_the_session_checks;
    {
        let (_host, _asked, screen) = screen("checking");
        assert!(
            !on(&field(&screen), "read_only"),
            "a word typed during a check arrives whole: the session checks it after this one"
        );
        assert!(says(&screen, "Checking…"), "the screen says it is checking");
    }

    phase a_failing_battery_is_said_under_the_field;
    {
        let (_host, _asked, screen) = screen("failing");
        assert!(says(&screen, "Battery at 4%. Plug in to keep this machine running."));
    }

    phase what_plays_is_shown_and_its_transport_asks_the_session;
    {
        let (_host, asked, mut screen) = screen("playing");
        let transport = screen
            .tree()
            .of_kind("ui.MediaTransport")
            .into_iter()
            .next()
            .expect("the screen shows what plays")
            .clone();
        assert_eq!(transport.props.get("title"), Some(&Value::text("Clair de lune")));
        for event in ["act_play_pause", "act_next", "act_previous"] {
            screen.fire(&transport.key, event).unwrap();
        }
        screen.poll_patches().unwrap();
        assert_eq!(asked.names(), ["play_pause", "next_track", "previous_track"]);
    }

    phase a_machine_that_says_little_shows_little;
    {
        let (_host, _asked, screen) = screen("minimal");
        assert!(screen.tree().of_kind("ui.MediaTransport").is_empty(), "nothing plays");
        for absent in ["Suspend", "Restart", "Shut down"] {
            assert!(button(&screen, absent).is_none(), "the session keeps {absent} from it");
        }
        assert!(
            !texts(screen.tree()).iter().any(|said| said.contains("notification")),
            "no news, nothing said of it"
        );
    }

    phase a_press_on_the_artwork_brings_up_a_keyboard_and_typing_puts_it_away;
    {
        let (_host, asked, mut screen) = screen("plain");
        assert!(screen.tree().of_kind("ui.KeyPad").is_empty(), "no keyboard until it is wanted");
        let ground = screen.tree().of_kind("ui.Backdrop")[0].key.clone();
        screen.fire(&ground, "press").unwrap();
        screen.poll_patches().unwrap();
        assert_eq!(screen.tree().of_kind("ui.KeyPad").len(), 1, "a press brings up its keyboard");
        let key = field(&screen).key;
        screen.edit(&key, &Value::text("s")).unwrap();
        screen.fire_with(&key, "changed", Some(&Value::text("s"))).unwrap();
        screen.poll_patches().unwrap();
        assert!(
            screen.tree().of_kind("ui.KeyPad").is_empty(),
            "a key typed on a real keyboard puts the screen's own away"
        );
        assert_eq!(asked.names(), ["type_password"]);
    }

    phase a_player_that_cannot_skip_offers_only_what_it_can_do;
    {
        let (_host, _asked, screen) = screen("cannot skip");
        let transport = screen.tree().of_kind("ui.MediaTransport")[0].clone();
        assert_eq!(transport.props.get("can_previous"), Some(&Value::Bool(false)));
        assert_eq!(transport.props.get("can_next"), Some(&Value::Bool(false)));
    }

    phase the_screens_own_keyboard_types_with_shift_and_symbols_and_unlocks;
    {
        let (_host, asked, mut screen) = screen("plain");
        let ground = screen.tree().of_kind("ui.Backdrop")[0].key.clone();
        screen.fire(&ground, "press").unwrap();
        screen.poll_patches().unwrap();
        let pad = |screen: &ViewInstance| screen.tree().of_kind("ui.KeyPad")[0].key.clone();
        // A press carries the key's place and where the finger was on the pad.
        let at = |key: i64| Value::List(vec![Value::Int(key), Value::List(vec![])]);
        // Letters: the digits, q…p, a…l, then Shift, z…m and Backspace, then the symbols key,
        // comma, space, full stop and Unlock.
        const SHIFT: i64 = 29;
        const A: i64 = 20;
        const SYMBOLS: i64 = 38;
        const AT: i64 = 10;
        // The last row on the symbols layer: the symbols key, comma, space, full stop, the hide
        // key and Unlock.
        const HIDE_ON_SYMBOLS: i64 = 34;
        const UNLOCK_ON_SYMBOLS: i64 = 35;
        for key in [SHIFT, A] {
            let pad = pad(&screen);
            screen.fire_with(&pad, "press", Some(&at(key))).unwrap();
            screen.poll_patches().unwrap();
        }
        let key = field(&screen).key;
        assert_eq!(screen.bound_value(&key), Some(Value::text("A")), "Shift capitalises one letter");
        for key in [SYMBOLS, AT] {
            let pad = pad(&screen);
            screen.fire_with(&pad, "press", Some(&at(key))).unwrap();
            screen.poll_patches().unwrap();
        }
        assert_eq!(screen.bound_value(&key), Some(Value::text("A@")), "the symbols layer types its own");
        let typed: Vec<Value> = asked
            .actions()
            .into_iter()
            .filter(|(name, _)| name == "type_password")
            .filter_map(|(_, args)| args.into_iter().find(|(name, _)| name == "password").map(|(_, value)| value))
            .collect();
        assert_eq!(typed, [Value::text("A"), Value::text("A@")], "every change is handed to the session");
        // The pad's own key puts it away, and the ground brings it back.
        let pad = pad(&screen);
        screen
            .fire_with(&pad, "press", Some(&at(HIDE_ON_SYMBOLS)))
            .unwrap();
        screen.poll_patches().unwrap();
        assert!(
            screen.tree().of_kind("ui.KeyPad").is_empty(),
            "the pad's own hide key puts it away"
        );
        screen.fire(&ground, "press").unwrap();
        screen.poll_patches().unwrap();
        let again = screen.tree().of_kind("ui.KeyPad")[0].key.clone();
        screen
            .fire_with(&again, "press", Some(&at(UNLOCK_ON_SYMBOLS)))
            .unwrap();
        screen.poll_patches().unwrap();
        assert_eq!(asked.names().last().map(String::as_str), Some("unlock"));
        assert_eq!(screen.bound_value(&key), Some(Value::text("")), "Unlock hands the password over");
    }

    phase a_quiet_screen_shows_the_artwork_and_takes_the_keys_that_wake_it;
    {
        let (_host, asked, mut screen) = screen("quiet");
        assert_eq!(
            screen.tree().of_kind("ui.Backdrop").len(),
            2,
            "the artwork dims under the prompt as well as standing under it"
        );
        // The person comes back and types: the keys that wake the screen land in the field.
        let key = field(&screen).key;
        screen.edit(&key, &Value::text("s")).unwrap();
        screen.fire_with(&key, "changed", Some(&Value::text("s"))).unwrap();
        screen.poll_patches().unwrap();
        assert_eq!(asked.names(), ["type_password"], "a quiet screen still takes what is typed");
    }

    phase the_prompt_stands_once_over_every_display;
    {
        let (_host, _asked, mut screen) = screen("two displays");
        // The artwork fills the window the displays make, so one backdrop paints on every
        // display; the prompt stands on the working display alone.
        screen.set_space("", tilolang_runtime::Space::from_rem(200.0, 67.5));
        screen.poll_patches().unwrap();
        assert_eq!(
            screen.tree().of_kind("ui.Backdrop").len(),
            1,
            "the artwork fills every display"
        );
        assert_eq!(screen.tree().of_kind("ui.TextInput").len(), 1, "one prompt");
    }
}
