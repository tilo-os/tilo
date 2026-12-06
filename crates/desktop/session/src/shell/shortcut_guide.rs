//! The shortcut guide in the session: the sheet over the desktop that names every key the desktop
//! answers, the chords each answers to now, and how to leave it.
//!
//! The guide explains one table, the one the session's keys resolve against
//! ([`crate::keys::SessionKeys`]); it is handed the same table rather than a copy, so a chord the
//! person changes reads as changed here too. The session publishes the guide as
//! `desktop:shortcut-guide`, shaped for the input in the person's hands and in their words, and the
//! shell draws it (`apps/tl/shell/guide.tl`). It stands in the surface stack while it is up, so the
//! keys the session does not hold back reach it.

use std::rc::Rc;

use serde_json::{Map, Value};
use settings_store::hardware::{ActionChord, ShortcutConfig};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_device_surfaces::overlays::{
    GuideButtons, GuideGesture, GuideGroup, GuideHost, GuideKeys, GuidePair, GuideRow,
    GuideShortcut, GuideTouch, GuideWords,
};
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_core::desktop::overlays::{Overlays, Part};
use tilo_ui_base::input::{ControllerButton, KeyboardBinding};

use crate::i18n::{t, t_args};
use crate::shell::guide::{Faces, Guide, GuideEffect, Host, Modality, Shortcut, State};

/// The guide's resource in the session's catalogue.
pub const SHORTCUT_GUIDE: &str = "desktop:shortcut-guide";

/// The guide as the session publishes it: the keys the desktop answers and how to change them.
#[derive(tilo_resource::Row)]
#[row(kind = "desktop.shortcut-guide", label = "Keyboard shortcuts", effects = GuideEffect)]
pub struct ShortcutGuideReading;

/// The guide's state, and the surface it stands in while it is up.
pub(crate) struct ShortcutGuide {
    /// What the guide explains and waits for, shared with the key surface.
    state: Rc<State>,
    overlays: Overlays,
}

impl ShortcutGuide {
    pub(crate) fn new(state: Rc<State>, overlays: Overlays) -> Self {
        Self { state, overlays }
    }

    /// Whether the guide is up.
    pub(crate) fn up(&self) -> bool {
        self.state.up()
    }

    /// The person asked for the guide, or asked for it to go: put it up with the keys as they are,
    /// or take it down.
    pub(crate) fn toggle(&self) {
        self.state.toggle();
        self.stand();
    }

    /// The machine can be touched, or no longer can: the guide shows its gestures while it can.
    pub(crate) fn set_touch(&self, touch: bool) {
        self.state.set_touch(touch);
    }

    /// Answer what the key surface caught for the guide, and keep its surface where its state
    /// is: a guide the stack took down (a press on its scrim, the stack's close) is down.
    pub(crate) fn follow(&self) {
        if self.state.up() && !self.overlays.is_open(Part::ShortcutGuide) {
            self.state.set_up(false);
        }
        self.state.follow();
    }

    /// The guide's surface up while the guide is, and down when it is not.
    fn stand(&self) {
        if self.state.up() {
            self.overlays.open(Part::ShortcutGuide, None);
        } else {
            self.overlays.close(Part::ShortcutGuide);
        }
    }

    /// The chords a held Super reaches on `shell` , from the table the guide explains.
    pub(crate) fn peek(
        &self,
        shell: crate::shell::guide::PeekShell,
    ) -> Vec<tilo_session_core::desktop::super_peek::PeekGroup> {
        crate::shell::guide::peek(&self.state.table().borrow(), shell)
    }

    /// Let the table follow `chords` , the keys the armed shortcuts answer: the keys claim them,
    /// the guide lists what each runs, and the apps' shortcuts step aside for them. Nothing is
    /// written to the person's settings: the chords are the shortcuts' own, taken from the
    /// workspaces they are saved in, and the table is what shows them.
    pub(crate) fn follow_trigger_chords(&self, chords: Vec<ActionChord>) {
        let mut table = self.state.table().borrow().clone();
        if !tilo_app_host::automation::replace_trigger_chords(&mut table, chords) {
            return;
        }
        self.state.set_table(table);
    }

    /// The guide as one of the session's services.
    pub(crate) fn served(&self) -> Served {
        Served {
            state: Rc::clone(&self.state),
            overlays: self.overlays.clone(),
            published: Value::Null,
        }
    }
}

/// The guide as one of the session's services: its reading and its actions.
pub(crate) struct Served {
    state: Rc<State>,
    overlays: Overlays,
    published: Value,
}

impl Served {
    fn now(&self) -> Value {
        if !self.state.up() {
            return reading(&Closed::default());
        }
        reading(&shown(
            &self.state.shaped(),
            self.state.touch(),
            self.state.host(),
        ))
    }
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<GuideEffect>(
            tilo_resource::LiveRow::typed::<ShortcutGuideReading>(
                SHORTCUT_GUIDE,
                t("session-resource-shortcut-guide"),
            )
            .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == SHORTCUT_GUIDE).then(|| self.now())
    }

    fn poll(&mut self) -> bool {
        let now = self.now();
        if now == self.published {
            return false;
        }
        self.published = now;
        true
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != SHORTCUT_GUIDE {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let effect = decode::<GuideEffect>(&self.resources(), resource, action, arguments)?;
        let done = effect == GuideEffect::Done;
        self.state.effect(effect);
        if done {
            self.overlays.close(Part::ShortcutGuide);
        }
        Ok(Started::Done(ActionOutput::default()))
    }
}

/// The guide while it is down.
#[derive(Default, serde::Serialize)]
struct Closed {
    open: bool,
    modality: &'static str,
    listening: Option<String>,
    refused: Option<String>,
    feedback: Option<String>,
    pairs: [(); 0],
    groups: [(); 0],
    notes: [(); 0],
    buttons: [(); 0],
    touch: Option<GuideTouch>,
    host: Option<GuideHost>,
    words: GuideWords,
}

/// The guide as it reads while it is up.
#[derive(serde::Serialize)]
struct Shown {
    open: bool,
    modality: &'static str,
    listening: Option<String>,
    refused: Option<String>,
    feedback: Option<String>,
    pairs: Vec<GuidePair>,
    groups: Vec<GuideGroup>,
    notes: Vec<String>,
    buttons: Vec<GuideButtons>,
    touch: Option<GuideTouch>,
    host: Option<GuideHost>,
    words: GuideWords,
}

/// The titles of the essentials' groups, in the order the guide shapes them.
const GROUP_TITLES: [&str; 4] = [
    "guide-group-windows",
    "guide-group-search",
    "guide-group-capture",
    "guide-published-heading",
];

fn shortcut(shortcut: &Shortcut) -> GuideShortcut {
    GuideShortcut {
        action: shortcut.action.clone(),
        label: shortcut.label.clone(),
        keys: shortcut.keys.key_names(),
    }
}

/// The guide as it reads while it is up, on a machine that can be `touch`ed or not, in a session
/// `host` keeps some keys from or not.
fn shown(guide: &Guide, touch: bool, host: Option<Host>) -> Shown {
    let family = guide
        .controller
        .unwrap_or(tilo_ui_base::ControllerFamily::Generic);
    Shown {
        open: true,
        modality: match guide.modality {
            Modality::Keys => "keys",
            Modality::Controller => "controller",
        },
        listening: guide.listening.clone(),
        refused: guide.message.clone(),
        feedback: feedback(guide),
        pairs: guide
            .pairs
            .iter()
            .map(|pair| GuidePair {
                label: pair.label.clone(),
                previous: shortcut(&pair.previous),
                next: shortcut(&pair.next),
                changed: pair.changed,
            })
            .collect(),
        groups: guide
            .essentials
            .iter()
            .enumerate()
            .map(|(index, rows)| GuideGroup {
                title: GROUP_TITLES
                    .get(index)
                    .map(|key| t(key))
                    .unwrap_or_default(),
                rows: rows
                    .iter()
                    .map(|row| GuideRow {
                        label: row.label.clone(),
                        keys: reaching(&row.keys, host)
                            .into_iter()
                            .enumerate()
                            .map(|(index, binding): (usize, &KeyboardBinding)| GuideKeys {
                                keys: binding.key_names(),
                                alternative: index > 0,
                            })
                            .collect(),
                        action: row.action.clone(),
                        changed: row.changed,
                    })
                    .collect(),
            })
            .collect(),
        notes: guide.notes.clone(),
        buttons: buttons(guide.faces),
        touch: touch.then(gestures),
        host: host.map(|host| GuideHost {
            host: host.name().to_owned(),
            keys: host.kept(),
            note: host.note(),
        }),
        words: GuideWords {
            title: t("guide-title"),
            done: t("guide-done"),
            reopen: t("guide-reopen-hint"),
            cancel: t("guide-listening-cancel"),
            navigation: t("guide-navigation-heading"),
            essentials: t("guide-essentials-heading"),
            pointer: t("guide-pointer"),
            reset: t("guide-reset"),
            unassigned: t("guide-unassigned"),
            controller_intro: t_args(
                "guide-controller-intro",
                &[(
                    "guide",
                    tilo_ui_base::i18n::ArgValue::Text(
                        ControllerButton::Guide.label(family).to_owned(),
                    ),
                )],
            ),
        },
    }
}

/// The chords of a row that reach the session past `host`: where the host keeps one and the row
/// has another, the other is the one shown. A row the host keeps every chord of shows them all, and
/// the host's note says why they do nothing.
fn reaching(alternatives: &[KeyboardBinding], host: Option<Host>) -> Vec<&KeyboardBinding> {
    let reach: Vec<&KeyboardBinding> = alternatives
        .iter()
        .filter(|binding| host.is_none_or(|host| !host.keeps(binding)))
        .collect();
    if reach.is_empty() {
        alternatives.iter().collect()
    } else {
        reach
    }
}

/// The touchscreen's gestures, and what each does.
fn gestures() -> GuideTouch {
    let row = |label: &str, gesture: &str, fingers: i64| GuideGesture {
        label: t(label),
        gesture: gesture.to_owned(),
        fingers,
    };
    GuideTouch {
        intro: t("guide-touch-intro"),
        rows: vec![
            row("guide-touch-focus-next-window", "swipe_left", 3),
            row("guide-touch-focus-previous-window", "swipe_right", 3),
            row("guide-touch-strip-above", "swipe_up", 3),
            row("guide-touch-strip-below", "swipe_down", 3),
            row("guide-touch-previous-workspace", "swipe_up", 4),
            row("guide-touch-next-workspace", "swipe_down", 4),
            row("guide-touch-open-overview", "pinch_in", 1),
            row("guide-touch-close-overview", "pinch_out", 1),
        ],
    }
}

/// What to press next while a key waits for its new chord, or why the last change was refused.
fn feedback(guide: &Guide) -> Option<String> {
    match (&guide.listening, &guide.message) {
        (Some(_) | None, Some(message)) => Some(message.clone()),
        (Some(action), None) => {
            let label = guide
                .pairs
                .iter()
                .flat_map(|pair| [&pair.previous, &pair.next])
                .find(|shortcut| &shortcut.action == action)
                .map_or_else(|| action.clone(), |shortcut| shortcut.label.clone());
            Some(t_args(
                "guide-press-new-shortcut",
                &[("action", tilo_ui_base::i18n::ArgValue::Text(label))],
            ))
        }
        (None, None) => None,
    }
}

/// The controller's buttons, by their places on the pad: the shell draws each in the legends of
/// the controller in the person's hands.
fn buttons(faces: Faces) -> Vec<GuideButtons> {
    use ControllerButton as B;
    let name = |button: B| {
        // A button serializes as the name of its place on the pad.
        serde_json::to_value(button)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let one = |button: B| (vec![name(button)], None);
    let both = |first: B, second: B| (vec![name(first)], Some(vec![name(second)]));
    let chord = |first: B, second: B| {
        (
            vec![name(B::Guide), name(first)],
            Some(vec![name(B::Guide), name(second)]),
        )
    };
    [
        ("guide-row-move-focus", both(B::DpadLeft, B::DpadRight)),
        ("guide-row-select", one(faces.confirm)),
        ("guide-row-back", one(faces.cancel)),
        ("guide-row-app-actions", one(faces.third)),
        ("guide-row-search", one(faces.fourth)),
        ("guide-row-tabs", both(B::LeftBumper, B::RightBumper)),
        (
            "guide-row-workspaces",
            both(B::LeftTrigger, B::RightTrigger),
        ),
        ("guide-overview", one(B::Select)),
        ("guide-row-this-guide", one(B::Start)),
        ("guide-row-windows", chord(B::DpadLeft, B::DpadRight)),
        ("guide-row-strips", chord(B::DpadUp, B::DpadDown)),
        (
            "guide-row-move-window",
            chord(B::LeftBumper, B::RightBumper),
        ),
        ("guide-row-quick-settings", one(B::Guide)),
    ]
    .into_iter()
    .map(|(label, (first, second))| GuideButtons {
        label: t(label),
        first,
        second,
    })
    .collect()
}

/// The apps' global shortcuts, told the table the desktop answers.
pub(crate) struct PortalShortcuts(pub(crate) tilo_portal::global_shortcuts::Shortcuts);

impl crate::shell::guide::AppShortcuts for PortalShortcuts {
    fn set_shortcut_table(&self, table: ShortcutConfig) {
        self.0.set_shortcut_table(table);
    }
}
