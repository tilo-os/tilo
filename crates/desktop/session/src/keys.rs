//! The keys the session answers wherever the keyboard is: the desktop's chords, Alt+Tab's walk and
//! the shortcut guide. A host offers this every press before the focused window or panel gets it,
//! as a [`Press`] in the toolkit's names; the device's own keys (levels, media, power, Print) and
//! the apps' shortcuts arrive already read by that host ([`Press::device`], [`Press::app_shortcut`]).
//! A press that is a chord of the desktop's one shortcut table ([`tilo_session_core::desktop::shortcuts`]) or a
//! device key becomes an invocation of a published action, run through the same API every other
//! caller uses; nothing here performs anything itself.

#![cfg_attr(
    target_arch = "wasm32",
    allow(
        dead_code,
        reason = "the page runs only the walk's keys; its other chords are its own"
    )
)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use tilo_actions::ActionAddress;
use tilo_session_core::surface::{KeyClaim, KeyModifiers};

use crate::shell::guide::{Caught, State as GuideState};
use tilo_session_core::desktop::osd::OsdKind;
use tilo_session_core::desktop::overlays::{Overlays, Part, SwitcherScope};
use tilo_session_core::desktop::verbs::CHROME_RESOURCE;
use tilo_session_core::shell::OVERLAYS;
use ui::shortcut_table::{FixedAction, KeyChord, ShortcutAction, ShortcutConfig};
use ui::winit::keyboard::{Key, NamedKey};

/// A press as the session's chords read it, whichever host's keyboard it came from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Press {
    /// The key as a chord names it: under Ctrl, Alt or Super, a letter outside the Latin script is
    /// the Latin key the same key types, so Ctrl+C copies whichever layout is typing.
    pub(crate) key: Key,
    /// The key with no modifier applied: what Escape is read by, whatever is held with it.
    pub(crate) bare: Key,
    pub(crate) modifiers: KeyModifiers,
    /// Pressed or released.
    pub(crate) pressed: bool,
    /// A press repeated while the key is held, not a new one.
    pub(crate) repeat: bool,
    /// The physical key: an app's shortcut is released by the key that held it.
    pub(crate) code: u32,
    /// The device's own key this is, as its host reads it: a level, the media, power or Print.
    pub(crate) device: Option<DeviceKey>,
    /// The app shortcut bound to this press, as its published resource.
    pub(crate) app_shortcut: Option<String>,
}

impl Press {
    /// The key and the modifiers held, as the shortcut tables and the desktop's chords match them.
    fn chord(&self) -> (Key, ui::winit::event::Modifiers) {
        (self.key.clone(), self.modifiers.state().into())
    }
}

/// A key the device has and the desktop answers wherever the keyboard is: what it runs, whether
/// holding it repeats it, and whether it works on the lock screen (it changes a level and reveals
/// nothing behind the lock).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DeviceKey {
    pub(crate) invocation: Invocation,
    pub(crate) repeats: bool,
    pub(crate) while_locked: bool,
}

/// One published action to invoke, with its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
    pub address: ActionAddress,
    pub arguments: serde_json::Map<String, serde_json::Value>,
    /// The readout to show once it ran (a hardware key's answer on screen).
    pub readout: Option<OsdKind>,
    /// The compositor's serial of the person's key press that asked for it, when one did: what
    /// it does runs as that press's.
    pub press: Option<u32>,
}

impl Invocation {
    /// `action` of `resource` , without arguments: asked by the person's press the session's
    /// keys are answering now, when they answer one.
    #[must_use]
    pub fn new(resource: &str, action: &str) -> Self {
        Self {
            address: ActionAddress::new(resource, action),
            arguments: serde_json::Map::new(),
            readout: None,
            press: tilo_session_core::surface::handled_press(),
        }
    }

    /// The same, showing the readout `kind` once it ran.
    #[must_use]
    pub const fn showing(mut self, kind: OsdKind) -> Self {
        self.readout = Some(kind);
        self
    }

    /// The same, asked by the person's press of `press` , the compositor's serial, when one asked
    /// for it: a hop that queued it after the press passed carries the press it answers.
    #[must_use]
    pub const fn pressed(mut self, press: Option<u32>) -> Self {
        self.press = press;
        self
    }

    /// The same, with `name` set to `value` .
    #[must_use]
    pub fn with(mut self, name: &str, value: impl Into<serde_json::Value>) -> Self {
        self.arguments.insert(name.to_owned(), value.into());
        self
    }

    /// The chrome's shortcut action for `action` .
    #[must_use]
    pub fn shortcut(action: ShortcutAction) -> Self {
        let id = serde_json::to_value(action)
            .ok()
            .and_then(|id| id.as_str().map(str::to_owned))
            .unwrap_or_default();
        Self::new(CHROME_RESOURCE, "shortcut").with("action", id)
    }
}

/// Invocations waiting for the session's API.
pub type Invocations = Rc<RefCell<Vec<Invocation>>>;

/// Chords pressed that run a saved shortcut's keyboard trigger, waiting for the automation host to
/// fire them.
pub type PressedChords = Rc<RefCell<Vec<KeyChord>>>;

/// Quick settings' resource, whose effects the notification and paste keys run.
pub const QUICK_SETTINGS: &str = "quick-settings.panel";

/// What the keys hand the rest of the session: the shortcuts the person's presses invoked, and the
/// chords an armed shortcut answers, which the automation host starts its run on.
#[derive(Clone, Default)]
pub(crate) struct Presses {
    pub invocations: Invocations,
    pub triggered: PressedChords,
}

/// The controller the person last drove the desktop with, and whether the keys being routed are
/// that controller's own rather than their fingers on a keyboard.
#[derive(Clone, Default)]
pub(crate) struct ControllerKeys {
    /// The controller the person last drove the desktop with, which a press of their own replaces:
    /// the guide then leads with the keyboard.
    pub(crate) last: Rc<Cell<Option<tilo_ui_base::ControllerFamily>>>,
    /// Whether the keys being routed are a controller's own, for its presses rather than
    /// the person's fingers on a keyboard.
    pub(crate) own: Rc<Cell<bool>>,
}

/// The keys typed in the same breath as the search chord, by evdev keycode, whether pressed and
/// whether the person pressed it: they wait for the search's field to take the keyboard, then
/// reach it in order, each as what it was.
pub(crate) type WaitingKeys = Rc<RefCell<Vec<(u32, bool, bool)>>>;

/// The search the person's chord opens: what its field takes, and the keys typed before it
/// stands.
#[derive(Clone, Default)]
pub(crate) struct SearchKeys {
    /// What the field has not taken yet, kept by the keys and replayed once it does.
    pub(crate) waiting: WaitingKeys,
    /// Whether the search's field stands and takes the keyboard: the session reads it each pass,
    /// after the shell drew its launcher.
    pub(crate) typing: Rc<Cell<bool>>,
    /// The desktop whose search is coming up.
    pub(crate) desktop: Option<tilo_session_core::desktop::state::DesktopHandle>,
}

/// What stands over the shell and what the keys owe it: Escape closes the topmost surface of the
/// stack that answers Escape. The stack hears no keys itself, so it says here what its keys are
/// worth.
#[derive(Clone, Default)]
pub(crate) struct ShellKeys {
    overlays: Overlays,
}

impl ShellKeys {
    /// The surfaces over the shell, as the session holds them.
    #[must_use]
    pub(crate) fn new(overlays: Overlays) -> Self {
        Self { overlays }
    }
}

/// Whether `key` is the key above Tab: `` ` ``, and `~` with Shift held.
fn above_tab(key: &Key) -> bool {
    matches!(key, Key::Character(typed) if typed == "`" || typed == "~")
}

/// What a press is to the window switcher Alt+Tab opened, or to the chord that opens it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitcherKey {
    /// Walk on (or back, with Shift), opening the walk over `opened` when it is not up yet.
    /// Everything else steps inside the scope already walking.
    Walk { back: bool, opened: SwitcherScope },
    /// Home and End: the window `at` places along the walk, `-1` the last.
    Place(i64),
    /// Enter, Space, or letting Alt go: go to the window the walk reached.
    Commit,
    /// Escape: close the panel and stay where the person was.
    Cancel,
    /// The walk takes the key and does nothing with it.
    Hold,
}

impl SwitcherKey {
    /// The session action it asks for: the walk, the place or the commit, as the session's own published
    /// action. `walking` is the scope of the walk already up: a walk going keeps it, so Alt+grave
    /// opens over the app in front's windows and Alt+Tab steps inside it.
    pub(crate) fn asks(self, walking: Option<SwitcherScope>) -> Option<Invocation> {
        match self {
            Self::Walk { back, opened } => {
                let scope = walking.unwrap_or(opened);
                Some(
                    Invocation::new(OVERLAYS, "walk-switcher")
                        .with("steps", if back { -1 } else { 1 })
                        .with("scope", scope.name()),
                )
            }
            Self::Place(at) => Some(Invocation::new(OVERLAYS, "select-switcher").with("at", at)),
            Self::Commit => Some(Invocation::new(OVERLAYS, "commit-switcher")),
            Self::Cancel => {
                Some(Invocation::new(OVERLAYS, "close-surface").with("part", "switcher"))
            }
            Self::Hold => None,
        }
    }
}

/// Alt+Tab's keys: the chord that opens the session's walk, and every key it answers while it is up.
#[derive(Clone)]
pub(crate) struct WalkKeys {
    walk: Overlays,
}

impl WalkKeys {
    pub(crate) const fn new(walk: Overlays) -> Self {
        Self { walk }
    }

    /// What `press` is to Alt+Tab's walk: the chord that opens it, what it does while it is up, or
    /// nothing when it is not the walk's at all. While the walk is up it is modal, as every
    /// desktop's switcher is: the keys are its own, and none of them reaches the window behind it.
    pub(crate) fn key(&self, press: &Press) -> Option<SwitcherKey> {
        let session = &self.walk;
        let held = press.modifiers;
        if !session.switcher_up() {
            // Alt+Tab walks the workspace's windows, and Alt with the key above Tab the ones the
            // app in front shows: fixed chords, as no shortcut table holds a modifier.
            if !press.pressed || !held.alt {
                return None;
            }
            if press.key == Key::Named(NamedKey::Tab) {
                return Some(SwitcherKey::Walk {
                    back: held.shift,
                    opened: SwitcherScope::Workspace,
                });
            }
            if above_tab(&press.key) && !held.ctrl && !held.logo {
                return Some(SwitcherKey::Walk {
                    back: held.shift,
                    opened: SwitcherScope::App,
                });
            }
            return None;
        }
        if !press.pressed {
            // Letting Alt go goes to the window the walk reached, whether the press was Alt's or
            // was lost to another seat: every other release is the walk's, and does nothing.
            let alt = press.key == Key::Named(NamedKey::Alt);
            return Some(if alt || !held.alt {
                SwitcherKey::Commit
            } else {
                SwitcherKey::Hold
            });
        }
        // A key still repeating after Alt came up does not walk: the walk ends on that release, and
        // a repeat must not choose another window.
        if press.repeat && !held.alt {
            return Some(SwitcherKey::Hold);
        }
        let walked = session.scope();
        let back = held.shift;
        Some(match &press.key {
            Key::Named(NamedKey::Tab) => SwitcherKey::Walk {
                back,
                opened: walked,
            },
            key if above_tab(key) => SwitcherKey::Walk {
                back,
                opened: walked,
            },
            Key::Named(NamedKey::Escape) => SwitcherKey::Cancel,
            Key::Named(NamedKey::Enter | NamedKey::Space) => SwitcherKey::Commit,
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => SwitcherKey::Walk {
                back: true,
                opened: walked,
            },
            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown) => SwitcherKey::Walk {
                back: false,
                opened: walked,
            },
            Key::Named(NamedKey::Home) => SwitcherKey::Place(0),
            Key::Named(NamedKey::End) => SwitcherKey::Place(-1),
            // A press without Alt settles on the window the walk reached: Alt came up without the
            // walk hearing it. It does not type into a window nobody chose yet.
            _ if !held.alt => SwitcherKey::Commit,
            _ => SwitcherKey::Hold,
        })
    }

    /// The scope of the walk already up: a walk going keeps it.
    fn walking(&self) -> Option<SwitcherScope> {
        self.walk.switcher_up().then(|| self.walk.scope())
    }

    /// How the walk claims `press`: the chord that opens it, and, while it is up, every key — its
    /// own Alt's release among them. A locked session, or one whose focused client holds the
    /// shortcuts, opens no walk. `None` when the press is not the walk's.
    pub(crate) fn claim(&self, press: &Press, locked: bool, inhibited: bool) -> Option<KeyClaim> {
        let action = self.key(press)?;
        let claim = if press.pressed && matches!(action, SwitcherKey::Walk { .. }) {
            KeyClaim::TakeRepeating
        } else {
            KeyClaim::Take
        };
        (self.walk.switcher_up() || (!locked && !inhibited)).then_some(claim)
    }
}

/// The session's sheets as its keys read them.
#[derive(Clone, Default)]
pub(crate) struct SheetKeys {
    /// Whether Super+P moved the display sheet's highlight on this opening, so Enter applies it.
    pub(crate) display_highlight: Rc<Cell<bool>>,
}

/// The surface that takes the session's keys; it shows nothing.
pub(crate) struct SessionKeys {
    /// The desktop's shortcut table, shared with the shortcut guide so the guide explains the
    /// chords the keys resolve against.
    shortcuts: Rc<RefCell<ShortcutConfig>>,
    /// The sheets over the shell: a question up holds the keys, and Super+P opens the display sheet.
    sheets: SheetKeys,
    pub(crate) invocations: Invocations,
    /// The chords pressed that run a saved shortcut's keyboard trigger: the automation host starts
    /// them, on the pass that follows.
    triggered: PressedChords,
    /// The shortcut guide's keys while it is up: what it holds back from the desktop behind it, and
    /// the chord it waits for.
    guide: Rc<GuideState>,
    /// What stands over the shell: Escape closes the topmost surface that answers it, and while one
    /// holds the keyboard a press is that surface's and not the window's.
    overlays: Overlays,
    /// Alt+Tab's keys: the chord that opens the session's walk, and the keys it answers while it is up.
    switcher: WalkKeys,
    /// The surfaces the shell draws over its windows: the one stack every view opens and closes
    /// through, which Escape puts away from the top.
    surfaces: Option<crate::device_lists::Surfaces>,
    /// The shortcut resources whose chords are held down, by key.
    held: RefCell<BTreeMap<u32, String>>,
    /// The controller the person last drove the desktop with, which a press of their own replaces:
    /// the guide then leads with the keyboard.
    controller: Rc<Cell<Option<tilo_ui_base::ControllerFamily>>>,
    /// Whether the keys being routed are a controller's own, for its presses rather than
    /// the person's fingers on a keyboard.
    controller_keys: Rc<Cell<bool>>,
    /// The search a chord opens: the keys typed before its field stands wait here.
    search: SearchKeys,
    /// Whether a press the keys held for the search is being answered now: the surface's `key`
    /// takes it no further.
    waiting_took: Cell<bool>,
    /// The keycodes whose presses the search is waiting for, and whether each was the person's:
    /// their releases go with them.
    waiting_held: RefCell<BTreeMap<u32, bool>>,
}

impl SessionKeys {
    /// The surfaces the shell draws over its windows, as the keys see them: Escape puts away the
    /// topmost one through the same walk every view closes through.
    #[must_use]
    pub(crate) fn with_surfaces(mut self, surfaces: Option<crate::device_lists::Surfaces>) -> Self {
        self.surfaces = surfaces;
        self
    }

    /// The search the person's chord opens, whose field takes the keys typed before it stands.
    #[must_use]
    pub(crate) fn with_search(mut self, search: SearchKeys) -> Self {
        self.search = search;
        self
    }

    pub(crate) fn new(
        shortcuts: Rc<RefCell<ShortcutConfig>>,
        presses: Presses,
        guide: Rc<GuideState>,
        session: ShellKeys,
        sheets: SheetKeys,
        controller: ControllerKeys,
    ) -> Self {
        let Presses {
            invocations,
            triggered,
        } = presses;
        let ControllerKeys {
            last: controller,
            own: controller_keys,
        } = controller;
        Self {
            shortcuts,
            sheets,
            invocations,
            triggered,
            guide,
            switcher: WalkKeys::new(session.overlays.clone()),
            overlays: session.overlays,
            surfaces: None,
            held: RefCell::new(BTreeMap::new()),
            controller,
            controller_keys,
            search: SearchKeys::default(),
            waiting_took: Cell::new(false),
            waiting_held: RefCell::new(BTreeMap::new()),
        }
    }

    /// Whether the search is coming up and its field does not take the keyboard yet: what the
    /// person types meanwhile waits for it rather than reaching the window under the palette.
    fn waits_for_search(&self) -> bool {
        if self.search.typing.get() {
            return false;
        }
        let Some(desktop) = &self.search.desktop else {
            return false;
        };
        desktop.search_coming() || desktop.search_open()
    }

    /// Hold `press` for the search's field, when it is a key the field is owed: a press, or the
    /// release of one held here. False for the release of a key pressed before the search came,
    /// which goes on to whoever had it.
    ///
    /// A press is the person's when the compositor routes it as their press: a key the session
    /// typed for a caller, or one from another device, is replayed as what it was.
    fn hold_for_search(&self, press: &Press) -> bool {
        if press.pressed {
            // Lock must take effect now, even if the launcher never acquires focus.
            if self.configured_action(press) == Some(ShortcutAction::Lock) {
                return false;
            }
            let person = tilo_session_core::surface::handled_press().is_some();
            self.waiting_held.borrow_mut().insert(press.code, person);
            self.search
                .waiting
                .borrow_mut()
                .push((press.code, true, person));
            return true;
        }
        self.release_for_search(press.code)
    }

    /// The release of a key the search waits for, which goes with its press.
    fn release_for_search(&self, code: u32) -> bool {
        let Some(person) = self.waiting_held.borrow_mut().remove(&code) else {
            return false;
        };
        self.search.waiting.borrow_mut().push((code, false, person));
        true
    }

    /// Ask the session for what a key of the walk's is worth: whether it was the walk's.
    fn walk_the_switcher(&self, press: &Press) -> bool {
        let walk = &self.switcher;
        let Some(key) = walk.key(press) else {
            return false;
        };
        if let Some(invocation) = key.asks(walk.walking()) {
            self.invocations.borrow_mut().push(invocation);
        }
        true
    }

    /// The surface `press` closes, by the stack's dismissal table: Escape, for the topmost surface
    /// that answers it. The surface is drawn elsewhere, so this surface is the one that hears it:
    /// the claim decides, and the answer runs the one close action that takes it down.
    fn closes_the_top_surface(&self, press: &Press) -> Option<Part> {
        (press.bare == Key::Named(NamedKey::Escape))
            .then(|| self.overlays.escape())
            .flatten()
    }

    /// Whether `press` puts away the surface the shell draws over its windows: Escape, when no
    /// menu of the stack is over it. The shell's own views keep no state of their own, so the same
    /// walk that closes a menu closes them, and the keys and a press on Done agree.
    fn closes_the_shell_surface(&self, press: &Press) -> bool {
        press.pressed
            && press.bare == Key::Named(NamedKey::Escape)
            && self
                .surfaces
                .as_ref()
                .is_some_and(crate::device_lists::Surfaces::close_top)
    }

    /// Whether `press` is the display sheet's chord, which puts the sheet up: Super+P, as the
    /// desktop's fixed table names it. A sheet that is up is not opened again: the chord moves the
    /// highlight inside it ([`Self::display_sheet_key`]).
    fn opens_the_display_sheet(&self, press: &Press) -> bool {
        if self.overlays.is_open(Part::Displays) {
            return false;
        }
        let Key::Character(letter) = &press.key else {
            return false;
        };
        let held = press.modifiers;
        letter.eq_ignore_ascii_case("p") && held.logo && !held.shift && !held.ctrl && !held.alt
    }

    /// What `press` asks of the display sheet while it is up: Super+P and Down move its highlight to
    /// the next layout, Up to the one before, and Enter applies the one they reached. Every other
    /// key is the sheet's view's.
    fn display_sheet_key(&self, press: &Press) -> Option<Invocation> {
        if !press.pressed || !self.overlays.is_open(Part::Displays) {
            return None;
        }
        let held = press.modifiers;
        match &press.key {
            Key::Character(letter)
                if letter.eq_ignore_ascii_case("p")
                    && held.logo
                    && !held.shift
                    && !held.ctrl
                    && !held.alt
                    && !press.repeat =>
            {
                Some(Invocation::new(crate::display_sheet::DISPLAY_SHEET, "next"))
            }
            Key::Named(step @ (NamedKey::ArrowDown | NamedKey::ArrowUp))
                if !held.logo && !held.shift && !held.ctrl && !held.alt =>
            {
                let action = if *step == NamedKey::ArrowDown {
                    "next"
                } else {
                    "previous"
                };
                Some(Invocation::new(crate::display_sheet::DISPLAY_SHEET, action))
            }
            Key::Named(NamedKey::Enter)
                if self.sheets.display_highlight.get()
                    && !held.logo
                    && !held.shift
                    && !held.ctrl
                    && !held.alt =>
            {
                Some(Invocation::new(
                    crate::display_sheet::DISPLAY_SHEET,
                    "apply",
                ))
            }
            _ => None,
        }
    }

    /// The desktop's shortcut `press` is bound to, as the table names it.
    fn configured_action(&self, press: &Press) -> Option<ShortcutAction> {
        let (logical, modifiers) = press.chord();
        let shortcuts = self.shortcuts.borrow();
        tilo_session_core::desktop::shortcuts::configured_shortcut_action(
            &shortcuts, &logical, modifiers,
        )
    }

    /// The fixed action `press` is: a chord Settings cannot rebind, answered before any app's.
    /// `None` for a chord the keys answer where they are resolved (the window walk, the workspace
    /// steps, the display sheet, Print) and for the accessibility chords, which have no native
    /// dispatcher yet.
    fn fixed_action(press: &Press) -> Option<FixedAction> {
        let (logical, modifiers) = press.chord();
        tilo_session_core::desktop::shortcuts::fixed_shortcut_action(&logical, modifiers)
    }

    /// The layout history `press` asks for: Ctrl+Alt+Z takes back the last change to the person's
    /// arrangement, Ctrl+Shift+Alt+Z puts it back. `None` for any other press.
    fn layout_history(press: &Press) -> Option<Invocation> {
        let Key::Character(letter) = &press.key else {
            return None;
        };
        let held = press.modifiers;
        if !(held.ctrl && held.alt) || held.logo || !letter.eq_ignore_ascii_case("z") {
            return None;
        }
        let action = if held.shift { "redo" } else { "undo" };
        Some(Invocation::new(tilo_session_core::layout::RESOURCE, action))
    }

    /// The chord of this press that runs a saved shortcut's keyboard trigger, which the session
    /// claims and the automation host fires. The chord is the table's because the automation put it
    /// there when it armed the shortcut, and it stays the session's until the next arming drops it.
    fn trigger_chord(&self, press: &Press) -> Option<KeyChord> {
        let (logical, modifiers) = press.chord();
        let chord =
            tilo_session_core::desktop::shortcuts::shortcut_chord_from_event(&logical, modifiers)?;
        let shortcuts = self.shortcuts.borrow();
        shortcuts
            .action_for(&chord)
            .filter(|bound| {
                tilo_automation::runs_shortcut(&bound.target.resource, &bound.target.action)
            })
            .map(|_| chord)
    }

    /// The key of the device's own or the desktop's that `press` is: what its host read, or F1,
    /// which names every key the desktop answers. F1 is the desktop's own key, which nothing may be
    /// bound to, so the guide opens whatever modifiers are held with it.
    fn device_key(press: &Press) -> Option<DeviceKey> {
        press.device.clone().or_else(|| {
            (press.key == Key::Named(NamedKey::F1)).then(|| DeviceKey {
                invocation: Invocation::shortcut(ShortcutAction::ShortcutHelp),
                repeats: false,
                while_locked: false,
            })
        })
    }

    /// The invocation a press is, and how it is claimed. `inhibited` while a focused client holds
    /// the desktop's shortcuts (a virtual machine, a remote desktop): only a device key and
    /// locking the session stay the desktop's then.
    pub(crate) fn resolve(
        &self,
        press: &Press,
        locked: bool,
        inhibited: bool,
    ) -> Option<(Invocation, KeyClaim)> {
        if let Some(device) = Self::device_key(press) {
            if locked && !device.while_locked {
                return None;
            }
            let claim = if device.repeats {
                KeyClaim::TakeRepeating
            } else {
                KeyClaim::Take
            };
            return Some((device.invocation, claim));
        }
        if locked {
            return None;
        }
        if inhibited {
            // The client showing another machine answers its own chords; locking this one is never
            // its to keep, or it could hide the way out of itself.
            let action = self.configured_action(press)?;
            return (action == ShortcutAction::Lock)
                .then(|| (Invocation::shortcut(action), KeyClaim::Take));
        }
        // Super+P is the display sheet's, as it is on every desktop: the keys the fixed table names
        // come before any app's chord.
        if self.opens_the_display_sheet(press) {
            return Some((
                Invocation::new(tilo_session_core::shell::DISPLAYS_RESOURCE, "open-sheet"),
                KeyClaim::Take,
            ));
        }
        // Ctrl+Alt+Z takes back the last change to the person's layout, and Ctrl+Shift+Alt+Z puts
        // it back: the shell's own arrangement, apart from the Ctrl+Z an app in front keeps for
        // its own text. The Tilo menu names both.
        if let Some(layout) = Self::layout_history(press) {
            return Some((layout, KeyClaim::Take));
        }
        // The fixed chords Settings cannot rebind are the desktop's before any app's, and run the
        // same verb their menu rows and an agent's invocation name.
        if let Some(action) = Self::fixed_action(press) {
            return Some((
                Invocation::new(CHROME_RESOURCE, "fixed-shortcut").with("action", action.id()),
                KeyClaim::Take,
            ));
        }
        // An app's bound shortcut is the person's answer to its sheet: it is pressed like the
        // desktop's own chords are.
        if let Some(resource) = &press.app_shortcut {
            return Some((Invocation::new(resource, "activate"), KeyClaim::Take));
        }
        let action = self.configured_action(press)?;
        Some((Invocation::shortcut(action), KeyClaim::Take))
    }

    /// Whether `invocation` is the desktop's way to the shortcut guide, which stays its own key
    /// while the guide is up.
    fn shows_the_guide(invocation: &Invocation) -> bool {
        *invocation == Invocation::shortcut(ShortcutAction::ShortcutHelp)
    }

    /// Whether `invocation` is the chord that opens the search.
    fn asks_the_search(invocation: &Invocation) -> bool {
        let search = Invocation::shortcut(ShortcutAction::Search);
        invocation.address == search.address
            && invocation
                .arguments
                .get("action")
                .and_then(|value| value.as_str())
                == search
                    .arguments
                    .get("action")
                    .and_then(|value| value.as_str())
    }

    /// A press the guide is up over: it answers only what is its own, and while it waits for a new
    /// chord, that press is the chord.
    fn guide_key(&self, press: &Press) {
        let resolved = self.resolve(press, false, false);
        // F1 and the desktop's help chord stay the guide's own way out, waiting for a chord or not.
        if let Some((invocation, _)) = &resolved
            && Self::shows_the_guide(invocation)
        {
            self.invocations.borrow_mut().push(invocation.clone());
            return;
        }
        // A device key changes a level or takes the screen: it is no chord of the desktop's table,
        // so it answers as it does without the guide.
        if Self::device_key(press).is_some() {
            if let Some((invocation, _)) = resolved {
                self.invocations.borrow_mut().push(invocation);
            }
            return;
        }
        if self.guide.listening().is_none() || press.repeat {
            // The guide is modal for everything else: a chord acts once it is gone.
            return;
        }
        if press.bare == Key::Named(NamedKey::Escape) {
            self.guide.stop_listening();
            self.guide.catch(Caught::Cancelled);
            return;
        }
        let (logical, modifiers) = press.chord();
        // A modifier held on its own is no chord, and no modifier is either.
        if let Some(chord) =
            tilo_session_core::desktop::shortcuts::shortcut_chord_from_event(&logical, modifiers)
        {
            self.guide.catch(Caught::Chord(chord));
        }
    }

    /// Whether `press` waits for a question drawn over the shell: a sheet asking the person
    /// something, or the question a display change asks, holds the keys.
    fn holds_for_a_question(&self, press: &Press) -> bool {
        Part::ALL
            .into_iter()
            .any(|part| part.holds_chords() && self.overlays.is_open(part))
            && Self::device_key(press).is_none()
            && (press.pressed || !self.held.borrow().contains_key(&press.code))
    }

    /// How the session claims `press`, offered before the focused window or panel gets it.
    pub(crate) fn claim(&self, press: &Press, locked: bool, inhibited: bool) -> KeyClaim {
        // The launcher's keys are its own field's, as the Rust shell's palette's were: the shell
        // covers the outputs while the launcher is up and its field takes Enter's row, or what was
        // typed. A session that claimed Enter swallowed it when the search had no row yet.
        // A question over the shell is modal: what is pressed is its answer, and no chord of the
        // desktop's acts beneath it (the overview, a strip, search would open under the question
        // and could not be used). A chord under Super is held back rather than answering the
        // question as its bare key would. A device key answers as it does anywhere, and an app's
        // shortcut held before the question came still hears its release.
        // The display sheet's own two chords, while it is up.
        if self.display_sheet_key(press).is_some() {
            return KeyClaim::Take;
        }
        if self.holds_for_a_question(press) {
            return if press.pressed && press.modifiers.logo {
                KeyClaim::Take
            } else {
                KeyClaim::Pass
            };
        }
        if self.guide.up() {
            if self.guide.listening().is_some() {
                // The guide waits for a shortcut's new keys: every press is that chord, and none of
                // them reaches what is behind it.
                return KeyClaim::Take;
            }
            // The guide is modal: a chord of the desktop's table or an app's shortcut must not act
            // on what it hides. A device key (the volume keys, F1) is no chord and answers as it
            // does without the guide.
            if Self::device_key(press).is_none() {
                if self.trigger_chord(press).is_some() {
                    return KeyClaim::Take;
                }
                return self
                    .resolve(press, locked, inhibited)
                    .map_or(KeyClaim::Pass, |(_, claim)| claim);
            }
        }
        if let Some(claim) = self.switcher.claim(press, locked, inhibited) {
            return claim;
        }
        // A key typed in the same breath as the search chord is the search's: until its field
        // takes the keyboard, it waits here rather than reaching the window under the palette.
        if !locked && !inhibited && self.waits_for_search() && self.hold_for_search(press) {
            self.waiting_took.set(true);
            return KeyClaim::Take;
        }
        // Escape goes to the centre's own view first: on a notice it
        // means Back. A popup over the centre still closes before either.
        if press.bare == Key::Named(NamedKey::Escape)
            && self.overlays.here() == tilo_session_core::desktop::overlays::Overlay::Centre
            && matches!(self.overlays.escape(), None | Some(Part::Centre))
        {
            return KeyClaim::Pass;
        }
        if self.closes_the_top_surface(press).is_some() || self.closes_the_shell_surface(press) {
            return KeyClaim::Take;
        }
        // A chord that runs a saved shortcut is the session's, as a chord of the desktop's own
        // table is: the shortcut fires rather than the window behind it. A locked session, or one
        // whose focused client holds the shortcuts, answers neither.
        if !locked && !inhibited && self.trigger_chord(press).is_some() {
            return KeyClaim::Take;
        }
        self.resolve(press, locked, inhibited)
            .map_or(KeyClaim::Pass, |(_, claim)| claim)
    }

    /// Answer a press the session claimed, or the release of one.
    pub(crate) fn answer(&self, press: &Press) {
        if self.waiting_took.replace(false) {
            return;
        }
        if let Some(invocation) = self.display_sheet_key(press) {
            self.invocations.borrow_mut().push(invocation);
            return;
        }
        if self.holds_for_a_question(press) {
            return;
        }
        if !press.pressed {
            // The release of a key the search waits for goes with its press.
            if self.waits_for_search() && self.release_for_search(press.code) {
                return;
            }
            // The app hears its shortcut released wherever the modifiers are by then: the chord is
            // remembered by the key that held it.
            if let Some(resource) = self.held.borrow_mut().remove(&press.code) {
                self.invocations
                    .borrow_mut()
                    .push(Invocation::new(&resource, "deactivate"));
            }
            // Letting Alt go is the walk's, wherever the press that opened it was recorded: the
            // switcher goes to the window it reached.
            self.walk_the_switcher(press);
            return;
        }
        // A press of the person's own: the guide leads with the keyboard again. The controller's
        // own presses reach here too, for its buttons, and say nothing about a keyboard.
        if !self.controller_keys.get() {
            self.controller.set(None);
        }
        if self.guide.up() {
            self.guide_key(press);
            return;
        }
        // Alt+Tab's walk answers the keys the session's switcher shows: the walk, its places, and the
        // press that settles it.
        if self.walk_the_switcher(press) {
            return;
        }
        if let Some(part) = self.closes_the_top_surface(press) {
            self.invocations
                .borrow_mut()
                .push(Invocation::new(OVERLAYS, "close-surface").with("part", part.as_str()));
            return;
        }
        // A chord of a saved shortcut's keyboard trigger starts the shortcut: the automation host
        // is handed the press on this pass.
        if let Some(chord) = self.trigger_chord(press) {
            self.triggered.borrow_mut().push(chord);
            return;
        }
        // A repeat of a key taken once is not run again (only a level key repeats); the host
        // repeats only keys claimed repeating.
        if let Some(resource) = &press.app_shortcut {
            self.held.borrow_mut().insert(press.code, resource.clone());
            self.invocations
                .borrow_mut()
                .push(Invocation::new(resource, "activate"));
            return;
        }
        if let Some((invocation, _)) = self.resolve(press, false, false) {
            // The search the chord asks for is not up for a turn: what the person types next is
            // its field's, not the window's.
            if Self::asks_the_search(&invocation)
                && let Some(desktop) = &self.search.desktop
            {
                desktop.expect_search();
            }
            self.invocations.borrow_mut().push(invocation);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::controls::SessionCommand;
    use crate::platform::keys::{
        CALCULATOR, CAPTURE_STUDIO, KEY_XF86_RFKILL, MEDIA, NETWORK, NativeKeys, SLEEP, SOUND,
    };
    use tilo_session_core::desktop::overlays::Overlay;
    use tilo_session_core::surface::{ShellSurface, SurfaceKey};
    use xkeysym::key as keysyms;

    /// The session's keys as this device hands them its presses: over `session`, with `guide`, the
    /// table `shortcuts`, answering into `presses` and `commands`.
    fn on_this_device(
        session: ShellKeys,
        guide: Rc<GuideState>,
        shortcuts: Rc<RefCell<ShortcutConfig>>,
        presses: Presses,
        commands: Rc<RefCell<Vec<SessionCommand>>>,
    ) -> NativeKeys {
        let keys = SessionKeys::new(
            shortcuts,
            presses,
            guide,
            session,
            SheetKeys::default(),
            ControllerKeys::default(),
        );
        NativeKeys::new(keys, None, commands)
    }

    /// The session's keys over `session`, with nothing else of theirs set.
    fn over(session: ShellKeys) -> NativeKeys {
        on_this_device(
            session,
            Rc::default(),
            Rc::default(),
            Presses::default(),
            Rc::default(),
        )
    }

    impl NativeKeys {
        fn resolve(
            &self,
            key: &SurfaceKey,
            locked: bool,
            inhibited: bool,
        ) -> Option<(Invocation, KeyClaim)> {
            self.keys.resolve(&self.press(key), locked, inhibited)
        }
    }

    fn key(keysym: u32, text: Option<char>, modifiers: KeyModifiers) -> SurfaceKey {
        SurfaceKey {
            keycode: 0,
            at: std::time::Instant::now(),
            pressed: true,
            repeat: false,
            keysym,
            unmodified_keysym: keysym,
            latin_keysym: keysym,
            text: text.map(String::from),
            modifiers,
        }
    }

    fn keys() -> NativeKeys {
        over(ShellKeys::default())
    }

    /// The key surface with the shortcut guide up, and the guide's shared keys.
    fn with_guide() -> (NativeKeys, Rc<GuideState>) {
        let guide: Rc<GuideState> = Rc::default();
        guide.set_up(true);
        let keys = on_this_device(
            ShellKeys::default(),
            guide.clone(),
            Rc::default(),
            Presses::default(),
            Rc::default(),
        );
        (keys, guide)
    }

    /// The key surface with the session's walk to answer to, and that walk.
    fn with_walk() -> (NativeKeys, Overlays) {
        let walk = Overlays::new();
        let keys = over(ShellKeys::new(walk.clone()));
        (keys, walk)
    }

    /// The modifiers `names` holds: `c` Ctrl, `a` Alt, `s` Shift, `l` the logo key.
    fn held(names: &str) -> KeyModifiers {
        KeyModifiers {
            ctrl: names.contains('c'),
            alt: names.contains('a'),
            shift: names.contains('s'),
            logo: names.contains('l'),
            caps_lock: false,
        }
    }

    /// What the keys asked the session for since the last call.
    fn asked(keys: &NativeKeys) -> Vec<Invocation> {
        keys.keys.invocations.borrow_mut().drain(..).collect()
    }

    fn surfaces(action: &str) -> Invocation {
        Invocation::new(OVERLAYS, action)
    }

    /// A release of `keysym` with `modifiers` held.
    fn released(keysym: u32, modifiers: KeyModifiers) -> SurfaceKey {
        SurfaceKey {
            pressed: false,
            ..key(keysym, None, modifiers)
        }
    }

    /// The shell's own history of the arrangement: Ctrl+Alt+Z takes the last change to the
    /// person's layout back, Ctrl+Shift+Alt+Z puts it back, whatever an app in front does with its
    /// own Ctrl+Z.
    #[test]
    fn ctrl_alt_z_takes_back_the_layout_and_shift_puts_it_back() {
        let mut keys = keys();
        let undo = key(keysyms::z, Some('z'), held("ac"));
        keys.key(&undo);
        assert_eq!(
            asked(&keys),
            vec![Invocation::new(tilo_session_core::layout::RESOURCE, "undo")],
            "Ctrl+Alt+Z takes back the last layout change"
        );
        let redo = key(keysyms::z, Some('z'), held("acs"));
        keys.key(&redo);
        assert_eq!(
            asked(&keys),
            vec![Invocation::new(tilo_session_core::layout::RESOURCE, "redo")],
            "Ctrl+Shift+Alt+Z puts it back"
        );
    }

    tilo_test_env::scenario! {
        fn the_alt_walk_opens_steps_and_settles_by_its_own_keys;

        phase alt_tab_opens_the_walk_and_shift_walks_it_back;
        {
            let (mut keys, _walk) = with_walk();
            let tab = key(keysyms::Tab, None, held("a"));
            assert_eq!(keys.claim_key(&tab, false, false), KeyClaim::TakeRepeating);
            keys.key(&tab);
            assert_eq!(
                asked(&keys),
                vec![
                    surfaces("walk-switcher")
                        .with("steps", 1)
                        .with("scope", "workspace")
                ],
                "Alt+Tab walks the workspace's windows on from the one in front"
            );

            let backwards = key(keysyms::Tab, None, held("as"));
            keys.key(&backwards);
            assert_eq!(
                asked(&keys),
                vec![
                    surfaces("walk-switcher")
                        .with("steps", -1)
                        .with("scope", "workspace")
                ],
                "Shift walks the other way"
            );
        }

        phase alt_and_the_key_above_tab_walk_the_front_apps_windows;
        {
            let (mut keys, _walk) = with_walk();
            let grave = key(keysyms::grave, Some('`'), held("a"));
            assert_eq!(
                keys.claim_key(&grave, false, false),
                KeyClaim::TakeRepeating
            );
            keys.key(&grave);
            assert_eq!(
                asked(&keys),
                vec![
                    surfaces("walk-switcher")
                        .with("steps", 1)
                        .with("scope", "app")
                ]
            );
            // The chord a text field types is nobody's walk: Ctrl or Super with the key above Tab.
            for other in [
                KeyModifiers {
                    ctrl: true,
                    ..held("a")
                },
                KeyModifiers {
                    logo: true,
                    ..held("a")
                },
            ] {
                let chord = key(keysyms::grave, Some('`'), other);
                assert_ne!(
                    keys.claim_key(&chord, false, false),
                    KeyClaim::TakeRepeating,
                    "{other:?} is no walk"
                );
                keys.key(&chord);
                assert!(asked(&keys).is_empty(), "{other:?} is no walk");
            }
        }

        phase a_lone_alt_is_no_walk_and_a_locked_session_opens_none;
        {
            let (mut keys, _walk) = with_walk();
            let alone = key(keysyms::Alt_L, None, held("a"));
            assert_eq!(keys.claim_key(&alone, false, false), KeyClaim::Pass);
            keys.key(&alone);
            assert!(
                asked(&keys).is_empty(),
                "a modifier on its own reaches the window"
            );

            let tab = key(keysyms::Tab, None, held("a"));
            assert_eq!(
                keys.claim_key(&tab, true, false),
                KeyClaim::Pass,
                "the lock takes no chord that walks the windows behind it"
            );
            assert_eq!(
                keys.claim_key(&tab, false, true),
                KeyClaim::Pass,
                "a client that holds the shortcuts opens no walk"
            );
        }

        phase the_walk_is_modal_while_it_is_up;
        {
            let (mut keys, walk) = with_walk();
            walk.walk(SwitcherScope::Workspace, 1);
            let letter = key(keysyms::a, Some('a'), held("a"));
            assert_eq!(
                keys.claim_key(&letter, false, false),
                KeyClaim::Take,
                "while the walk is up no key reaches the window behind it"
            );
            keys.key(&letter);
            assert!(
                asked(&keys).is_empty(),
                "an unbound key holds the walk where it is"
            );
            // Locked or not, a walk that is up hears its own keys: it is over the lock too.
            for locked in [false, true] {
                assert_eq!(keys.claim_key(&letter, locked, false), KeyClaim::Take);
            }
        }

        phase letting_alt_go_goes_to_the_window_the_walk_reached;
        {
            let (mut keys, walk) = with_walk();
            walk.walk(SwitcherScope::Workspace, 1);
            let let_go = released(keysyms::Alt_L, KeyModifiers::default());
            assert_eq!(keys.claim_key(&let_go, false, false), KeyClaim::Take);
            keys.key(&let_go);
            assert_eq!(asked(&keys), vec![surfaces("commit-switcher")]);

            // Any other key released with Alt still down is the walk's and does nothing.
            let tab = released(keysyms::Tab, held("a"));
            keys.key(&tab);
            assert!(asked(&keys).is_empty(), "releasing Tab is no answer");
            // A key released once Alt came up commits too: Alt's own release was lost.
            let stray = released(keysyms::a, KeyModifiers::default());
            keys.key(&stray);
            assert_eq!(asked(&keys), vec![surfaces("commit-switcher")]);
        }

        phase escape_closes_the_walk_and_enter_goes_to_it;
        {
            let (mut keys, walk) = with_walk();
            walk.walk(SwitcherScope::Workspace, 1);
            let escape = key(keysyms::Escape, None, held("a"));
            assert_eq!(keys.claim_key(&escape, false, false), KeyClaim::Take);
            keys.key(&escape);
            assert_eq!(
                asked(&keys),
                vec![surfaces("close-surface").with("part", "switcher")]
            );

            for commit in [keysyms::Return, keysyms::KP_Enter, keysyms::space] {
                let key = key(commit, None, held("a"));
                keys.key(&key);
                assert_eq!(
                    asked(&keys),
                    vec![surfaces("commit-switcher")],
                    "{commit:#x}"
                );
            }
        }

        phase home_end_and_the_arrows_move_inside_the_walk;
        {
            let (mut keys, walk) = with_walk();
            walk.walk(SwitcherScope::Workspace, 1);
            let home = key(keysyms::Home, None, held("a"));
            keys.key(&home);
            assert_eq!(
                asked(&keys),
                vec![surfaces("select-switcher").with("at", 0)]
            );
            let end = key(keysyms::End, None, held("a"));
            keys.key(&end);
            assert_eq!(
                asked(&keys),
                vec![surfaces("select-switcher").with("at", -1)]
            );
            for (arrow, steps) in [
                (keysyms::Left, -1),
                (keysyms::Up, -1),
                (keysyms::Right, 1),
                (keysyms::Down, 1),
            ] {
                let arrow = key(arrow, None, held("a"));
                keys.key(&arrow);
                assert_eq!(
                    asked(&keys),
                    vec![
                        surfaces("walk-switcher")
                            .with("steps", steps)
                            .with("scope", "workspace")
                    ],
                    "an arrow steps the walk: {steps}"
                );
            }
        }

        phase a_walk_going_keeps_its_scope_and_the_other_chord_starts_it_again;
        {
            let (mut keys, walk) = with_walk();
            // A walk in the app's scope: Tab and the key above Tab both step inside it.
            walk.walk(SwitcherScope::App, 1);
            for keysym in [keysyms::Tab, keysyms::grave] {
                let step = key(keysym, None, held("a"));
                keys.key(&step);
                assert_eq!(
                    asked(&keys),
                    vec![
                        surfaces("walk-switcher")
                            .with("steps", 1)
                            .with("scope", "app")
                    ],
                    "a walk going keeps the windows it crosses: {keysym:#x}"
                );
            }
            // The other chord does not cross to the other scope in a walk going: it steps, as it always
            // has. The scope is the chord that opened the walk.
            let (mut keys, walk) = with_walk();
            walk.walk(SwitcherScope::Workspace, 1);
            let grave = key(keysyms::grave, Some('`'), held("a"));
            keys.key(&grave);
            assert_eq!(
                asked(&keys),
                vec![
                    surfaces("walk-switcher")
                        .with("steps", 1)
                        .with("scope", "workspace")
                ]
            );
            // Alt let go and pressed again with the key above Tab opens the app's walk.
            walk.hide(Overlay::Switcher);
            walk.forget_walk();
            keys.key(&grave);
            assert_eq!(
                asked(&keys),
                vec![
                    surfaces("walk-switcher")
                        .with("steps", 1)
                        .with("scope", "app")
                ]
            );
        }

        phase a_press_without_alt_settles_the_walk_and_its_repeats_do_not;
        {
            let (mut keys, walk) = with_walk();
            walk.walk(SwitcherScope::Workspace, 1);
            let typing = key(keysyms::a, Some('a'), KeyModifiers::default());
            assert_eq!(keys.claim_key(&typing, false, false), KeyClaim::Take);
            keys.key(&typing);
            assert_eq!(
                asked(&keys),
                vec![surfaces("commit-switcher")],
                "Alt came up without the walk hearing it: the press settles the walk"
            );

            let (mut keys, walk) = with_walk();
            walk.walk(SwitcherScope::Workspace, 1);
            let repeat = SurfaceKey {
                repeat: true,
                ..key(keysyms::a, Some('a'), KeyModifiers::default())
            };
            assert_eq!(keys.claim_key(&repeat, false, false), KeyClaim::Take);
            keys.key(&repeat);
            assert!(
                asked(&keys).is_empty(),
                "a key still repeating as Alt comes up does not choose another window"
            );
        }
    }

    tilo_test_env::scenario! {
        fn what_is_up_over_the_desktop_holds_or_takes_its_chords;

        phase a_question_over_the_shell_holds_the_desktop_chords;
        // A question over the shell holds the keys: no chord of the sessiontop's opens anything beneath
        // it, and once it is answered the chords act again.
        {
            let overlays = Overlays::new();
            let mut keys = NativeKeys::new(
                SessionKeys::new(
                    Rc::default(),
                    Presses::default(),
                    Rc::default(),
                    ShellKeys::new(overlays.clone()),
                    SheetKeys::default(),
                    ControllerKeys::default(),
                ),
                None,
                Rc::default(),
            );
            let tab = key(keysyms::Tab, None, held("a"));
            let overview = key(keysyms::Tab, None, held("l"));
            overlays.open(Part::WorkspaceSettings, None);
            assert_eq!(
                keys.claim_key(&tab, false, false),
                KeyClaim::Pass,
                "the question takes the chord, and nothing opens beneath it"
            );
            assert_eq!(
                keys.claim_key(&overview, false, false),
                KeyClaim::Take,
                "a chord under Super is held back, not typed into the question"
            );
            keys.key(&overview);
            assert!(asked(&keys).is_empty());
            overlays.close(Part::WorkspaceSettings);
            assert_eq!(keys.claim_key(&tab, false, false), KeyClaim::TakeRepeating);
        }

        phase escape_closes_the_quick_settings;
        {
            // The shell draws the quick settings: Escape closes the surface. The compositor
            // offers the press to the claim first, and the surface that claimed it hears it: the
            // claim only decides, the answer runs the one close action.
            let overlays = Overlays::new();
            overlays.open(Part::QuickSettings, None);
            let escape = key(keysyms::Escape, None, KeyModifiers::default());
            let mut shell = over(ShellKeys::new(overlays));
            assert_eq!(shell.claim_key(&escape, false, false), KeyClaim::Take);
            shell.key(&escape);
            assert_eq!(
                asked(&shell),
                vec![Invocation::new(OVERLAYS, "close-surface").with("part", "quick-settings")]
            );
        }

        phase escape_closes_the_window_menu_through_the_one_close_action;
        {
            // A menu of the stack is cited by the reading the view draws from, so Escape must
            // reach the close action: a claim that closed it itself would leave the reading up.
            let overlays = Overlays::new();
            overlays.open(Part::WindowMenu, None);
            let escape = key(keysyms::Escape, None, KeyModifiers::default());
            let mut shell = over(ShellKeys::new(overlays));
            assert_eq!(shell.claim_key(&escape, false, false), KeyClaim::Take);
            assert!(
                shell.keys.overlays.is_open(Part::WindowMenu),
                "the claim leaves the surface up for the answer to close"
            );
            shell.key(&escape);
            assert_eq!(
                asked(&shell),
                vec![Invocation::new(OVERLAYS, "close-surface").with("part", "window-menu")]
            );
        }

        phase the_shortcut_guide_holds_back_the_desktops_chords_while_it_is_up;
        {
            let (mut keys, guide) = with_guide();
            let logo = held("l");
            let space = key(keysyms::space, Some(' '), logo);
            assert_eq!(keys.claim_key(&space, false, false), KeyClaim::Take);
            keys.key(&space);
            assert!(
                keys.keys.invocations.borrow().is_empty(),
                "search must not open on the guide: {:?}",
                keys.keys.invocations.borrow()
            );
            // The guide's own key still reaches the desktop, which closes it.
            let f1 = key(keysyms::F1, None, KeyModifiers::default());
            assert_eq!(keys.claim_key(&f1, false, false), KeyClaim::Take);
            keys.key(&f1);
            assert_eq!(
                keys.keys.invocations.borrow().as_slice(),
                [Invocation::shortcut(ShortcutAction::ShortcutHelp)]
            );
            // A key that answers nothing at all is not the guide's to take: the sheet behind it moves
            // its focus with Tab.
            let tab = key(keysyms::Tab, None, KeyModifiers::default());
            assert_eq!(keys.claim_key(&tab, false, false), KeyClaim::Pass);
            // A hardware key changes a level whatever is on screen.
            let volume = key(
                keysyms::XF86_AudioRaiseVolume,
                None,
                KeyModifiers::default(),
            );
            assert_eq!(
                keys.claim_key(&volume, false, false),
                KeyClaim::TakeRepeating
            );
            keys.keys.invocations.borrow_mut().clear();
            keys.key(&volume);
            assert_eq!(
                keys.keys.invocations.borrow().as_slice(),
                [Invocation::new(SOUND, "volume-up").showing(OsdKind::Volume)]
            );
            assert_eq!(guide.take_caught(), []);
        }

        phase the_shortcut_guide_takes_the_next_chord_while_it_waits;
        {
            let (mut keys, guide) = with_guide();
            guide.listen_for("search");
            let control = held("c");
            let j = key(keysyms::j, Some('j'), control);
            assert_eq!(keys.claim_key(&j, false, false), KeyClaim::Take);
            keys.key(&j);
            assert_eq!(
                guide.take_caught(),
                [Caught::Chord(KeyChord::parse("Ctrl+J").expect("a chord"))]
            );
            assert!(
                keys.keys.invocations.borrow().is_empty(),
                "the chord is the guide's, not the desktop's"
            );
            // A modifier on its own is no chord.
            let shift = key(keysyms::Shift_L, None, held("s"));
            keys.key(&shift);
            assert_eq!(guide.take_caught(), []);
            // Escape leaves the waiting to the guide, which stays up.
            let escape = key(keysyms::Escape, None, KeyModifiers::default());
            assert_eq!(keys.claim_key(&escape, false, false), KeyClaim::Take);
            keys.key(&escape);
            assert_eq!(guide.take_caught(), [Caught::Cancelled]);
            assert_eq!(guide.listening(), None);
            assert!(guide.up(), "the guide itself stays up");
        }

        phase a_client_holding_the_shortcuts_keeps_the_chords_but_not_the_way_to_lock;
        {
            let mut keys = keys();
            let logo = held("l");
            let tab = key(keysyms::Tab, None, logo);
            assert_eq!(keys.claim_key(&tab, false, false), KeyClaim::Take);
            assert_eq!(
                keys.claim_key(&tab, false, true),
                KeyClaim::Pass,
                "the virtual machine answers its own Tab"
            );
            // Locking the session stays the desktop's: a machine that could hold that chord could hide
            // the way out of itself.
            let lock = key(keysyms::l, Some('l'), logo);
            assert_eq!(keys.claim_key(&lock, false, false), KeyClaim::Take);
            assert_eq!(keys.claim_key(&lock, false, true), KeyClaim::Take);
            keys.keys.invocations.borrow_mut().clear();
            keys.key(&lock);
            assert_eq!(
                keys.keys.invocations.borrow().as_slice(),
                [Invocation::shortcut(ShortcutAction::Lock)]
            );
            // A hardware key changes a level whatever a client holds.
            let volume = key(
                keysyms::XF86_AudioRaiseVolume,
                None,
                KeyModifiers::default(),
            );
            assert_eq!(
                keys.claim_key(&volume, false, true),
                KeyClaim::TakeRepeating
            );
        }
    }

    #[test]
    fn lock_does_not_wait_for_the_search_field() {
        use tilo_desktop_model::Layout;
        use tilo_session_core::desktop::state::DesktopHandle;

        let mut keys = keys();
        let desktop = DesktopHandle::new(Layout::default(), 7);
        desktop.expect_search();
        keys.keys.search.desktop = Some(desktop);
        let letter = key(keysyms::a, Some('a'), KeyModifiers::default());
        assert_eq!(keys.claim_key(&letter, false, false), KeyClaim::Take);
        keys.key(&letter);
        let lock = key(keysyms::l, Some('l'), held("l"));
        assert_eq!(keys.claim_key(&lock, false, false), KeyClaim::Take);
        keys.key(&lock);
        assert_eq!(
            keys.keys.invocations.borrow().as_slice(),
            [Invocation::shortcut(ShortcutAction::Lock)]
        );
        assert_eq!(keys.keys.search.waiting.borrow().len(), 1);
    }

    #[test]
    fn the_key_surface_draws_no_frame() {
        let mut keys = keys();
        assert!(
            !keys.prepare_frame(),
            "the keys take chords and pass the rest on: a frame is never theirs"
        );
    }

    tilo_test_env::scenario! {
        fn a_chord_resolves_to_the_action_it_names;

        phase the_device_keys_run_their_actions_and_the_lock_keeps_what_it_hides;
        // The device's keys and F1, unlocked and locked: a level key repeats and works on the lock
        // screen, a key that opens something or takes the screen waits for the unlock; the sleep key
        // sleeps whatever the power button is set to; Print opens the studio, or with Shift takes the
        // whole display and with Alt the window in front, as the studio's own actions take them.
        {
            let keys = keys();
            let none = KeyModifiers::default();
            let take = |invocation: Invocation| Some((invocation, KeyClaim::Take));
            let volume = Invocation::new(SOUND, "volume-up").showing(OsdKind::Volume);
            let airplane =
                Invocation::new(NETWORK, "toggle-airplane-mode").showing(OsdKind::AirplaneMode);
            let play = Invocation::new(MEDIA, "play-pause").showing(OsdKind::Play);
            let calculator = Invocation::new(CHROME_RESOURCE, "open-app").with("app", CALCULATOR);
            let studio = Invocation::new(CAPTURE_STUDIO, "open").with(
                "mode",
                serde_json::to_value(ui::floating_surface::CaptureStudioProtocolMode::Screenshot)
                    .unwrap_or_default(),
            );
            let screenshot = |source: &str| {
                Invocation::new(CAPTURE_STUDIO, "screenshot").with("source", source.to_owned())
            };
            let help = Invocation::shortcut(ShortcutAction::ShortcutHelp);
            assert_eq!(help.arguments["action"], "shortcut_help");
            let sleep = take(Invocation::new(SLEEP, "sleep"));
            let repeating = Some((volume, KeyClaim::TakeRepeating));
            for (name, keysym, held, unlocked, locked) in [
                (
                    "volume",
                    keysyms::XF86_AudioRaiseVolume,
                    none,
                    repeating.clone(),
                    repeating,
                ),
                ("airplane", KEY_XF86_RFKILL, none, take(airplane), None),
                (
                    "play",
                    keysyms::XF86_AudioPlay,
                    none,
                    take(play.clone()),
                    take(play),
                ),
                (
                    "calculator",
                    keysyms::XF86_Calculator,
                    none,
                    take(calculator),
                    None,
                ),
                ("sleep", keysyms::XF86_Sleep, none, sleep.clone(), None),
                ("suspend", keysyms::XF86_Suspend, none, sleep.clone(), None),
                ("standby", keysyms::XF86_Standby, none, sleep, None),
                ("print", keysyms::Print, none, take(studio), None),
                (
                    "shift+print",
                    keysyms::Print,
                    held("s"),
                    take(screenshot("display")),
                    None,
                ),
                (
                    "alt+print",
                    keysyms::Print,
                    held("a"),
                    take(screenshot("window")),
                    None,
                ),
                ("F1", keysyms::F1, none, take(help), None),
            ] {
                let press = key(keysym, None, held);
                assert_eq!(keys.resolve(&press, false, false), unlocked, "{name}");
                assert_eq!(keys.resolve(&press, true, false), locked, "{name} locked");
            }
        }

        phase a_chord_on_a_cyrillic_layout_is_the_latin_key_of_that_key;
        {
            let keys = keys();
            let logo = held("l");
            // The key a US keyboard labels L types `д` on a Russian layout; the chord is the Latin
            // letter the same key carries on US.
            let mut cyrillic = key(keysyms::Cyrillic_de, Some('д'), logo);
            cyrillic.latin_keysym = u32::from('l');
            assert_eq!(
                keys.resolve(&cyrillic, false, false),
                Some((Invocation::shortcut(ShortcutAction::Lock), KeyClaim::Take))
            );
            // Without the Latin key on that layout, it is no chord at all.
            cyrillic.latin_keysym = keysyms::Cyrillic_de;
            assert_eq!(keys.resolve(&cyrillic, false, false), None);
        }

        phase chords_of_the_shortcut_table_become_the_chromes_shortcut_action;
        {
            let keys = keys();
            let logo = held("l");
            let tab = key(keysyms::Tab, None, logo);
            assert_eq!(
                keys.resolve(&tab, false, false),
                Some((
                    Invocation::shortcut(ShortcutAction::WorkspaceOverview),
                    KeyClaim::Take
                ))
            );
            assert_eq!(
                Invocation::shortcut(ShortcutAction::WorkspaceOverview).arguments["action"],
                "workspace_overview"
            );
            // Chords wait while the session is locked; plain typing is never one.
            assert_eq!(keys.resolve(&tab, true, false), None);
            let a = key(keysyms::a, Some('a'), KeyModifiers::default());
            assert_eq!(keys.resolve(&a, false, false), None);
        }

        phase the_fixed_chords_run_the_chrome_verb_their_menu_rows_name;
        {
            let keys = keys();
            let logo = held("l");
            let shift_logo = KeyModifiers {
                shift: true,
                ..logo
            };
            let alt = held("a");
            let fixed = |id: &str| {
                Some((
                    Invocation::new(CHROME_RESOURCE, "fixed-shortcut").with("action", id),
                    KeyClaim::Take,
                ))
            };
            for (pressed, id) in [
                (key(keysyms::w, Some('w'), logo), "fixed-close-tab"),
                (key(keysyms::F4, None, alt), "fixed-close-tab"),
                (key(keysyms::n, Some('n'), logo), "fixed-new-window"),
                (key(keysyms::t, Some('t'), logo), "fixed-duplicate-tab"),
                (key(keysyms::Return, None, logo), "fixed-open-terminal"),
                (key(keysyms::s, Some('s'), logo), "fixed-strip-switcher"),
                (
                    key(keysyms::s, Some('S'), shift_logo),
                    "fixed-capture-screenshot",
                ),
                (
                    key(keysyms::p, Some('P'), shift_logo),
                    "fixed-picture-in-picture",
                ),
                (
                    key(keysyms::r, Some('R'), shift_logo),
                    "fixed-save-recent-replay",
                ),
                (key(keysyms::h, Some('h'), logo), "fixed-workspace-history"),
                (
                    key(keysyms::h, Some('H'), shift_logo),
                    "fixed-explore-workspace-history",
                ),
                (key(keysyms::Escape, None, logo), "fixed-stop-remote-input"),
            ] {
                assert_eq!(keys.resolve(&pressed, false, false), fixed(id), "{id}");
            }
            // The chords the keys answer where they resolve keep that answer: the window walk, the
            // workspace steps, the display sheet and Print.
            for answered_before in [
                key(keysyms::Tab, None, held("a")),
                key(keysyms::Page_Up, None, logo),
                key(keysyms::p, Some('p'), logo),
                key(keysyms::Print, None, KeyModifiers::default()),
            ] {
                let resolved = keys.resolve(&answered_before, false, false);
                assert!(
                    resolved
                        .as_ref()
                        .is_none_or(|(invocation, _)| invocation.address.action != "fixed-shortcut"),
                    "{resolved:?}"
                );
            }
        }

        phase a_shortcuts_chord_is_claimed_and_handed_to_the_automation_host;
        {
            let shortcuts = Rc::new(RefCell::new(ShortcutConfig::default()));
            let triggered = PressedChords::default();
            let mut keys = on_this_device(
                ShellKeys::default(),
                Rc::default(),
                Rc::clone(&shortcuts),
                Presses {
                    invocations: Invocations::default(),
                    triggered: Rc::clone(&triggered),
                },
                Rc::default(),
            );
            let chord = KeyChord::parse("ctrl+alt+j").expect("a chord");
            // Nothing armed: the chord is nobody's, and types into what is up.
            assert_eq!(
                keys.claim_key(&key(keysyms::j, Some('j'), held("ca")), false, false),
                KeyClaim::Pass
            );
            // The automation armed a shortcut on that chord: the session answers it, and hands the
            // press on once.
            let mut table = shortcuts.borrow().clone();
            assert!(tilo_app_host::automation::replace_trigger_chords(
                &mut table,
                vec![settings_store::hardware::ActionChord {
                    chord: chord.clone(),
                    target: tilo_app_host::automation::chord_target("workspace", "tidy"),
                    label: "Run Tidy".into(),
                }],
            ));
            *shortcuts.borrow_mut() = table;
            let press = key(keysyms::j, Some('j'), held("ca"));
            assert_eq!(keys.claim_key(&press, false, false), KeyClaim::Take);
            assert_eq!(
                keys.claim_key(&press, true, false),
                KeyClaim::Pass,
                "a locked session runs no shortcut"
            );
            keys.key(&press);
            assert_eq!(triggered.borrow().as_slice(), [chord]);
            assert!(
                keys.keys.invocations.borrow().is_empty(),
                "the shortcut starts on the automation host, not as a desktop action"
            );
        }

        phase control_alt_function_keys_ask_for_a_virtual_terminal;
        // Ctrl+Alt+F3 asks the session to leave for the third virtual terminal,
        // and a locked session takes no such chord: the way out of a desktop that
        // cannot give the machine back is not a way around the lock.
        {
            let commands = Rc::new(RefCell::new(Vec::new()));
            let mut keys = on_this_device(
                ShellKeys::default(),
                Rc::default(),
                Rc::default(),
                Presses::default(),
                Rc::clone(&commands),
            );
            let chord = held("ca");
            assert_eq!(
                keys.claim_key(&key(keysyms::F3, None, chord), false, false),
                KeyClaim::Take
            );
            assert_eq!(
                commands.borrow().as_slice(),
                [SessionCommand::SwitchVt { vt: 3 }]
            );
            // A layout that types another character on that key still names the terminal: the chord is
            // the key the US keyboard calls F4.
            let mut other = key(keysyms::Cyrillic_ze, Some('з'), chord);
            other.latin_keysym = keysyms::F4;
            assert_eq!(keys.claim_key(&other, false, false), KeyClaim::Take);
            assert_eq!(
                commands.borrow().as_slice(),
                [
                    SessionCommand::SwitchVt { vt: 3 },
                    SessionCommand::SwitchVt { vt: 4 }
                ]
            );
            // The same keys without Alt, or on a locked session, are not the session's to take.
            let plain = held("c");
            assert_eq!(
                keys.claim_key(&key(keysyms::F3, None, plain), false, false),
                KeyClaim::Pass
            );
            assert_eq!(
                keys.claim_key(&key(keysyms::F3, None, chord), true, false),
                KeyClaim::Pass
            );
            assert_eq!(
                commands.borrow().len(),
                2,
                "only the chords the person pressed left the session"
            );
        }
    }
}
