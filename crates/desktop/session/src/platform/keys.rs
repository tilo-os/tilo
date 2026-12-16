//! The keys this device has and the session answers on it: the levels, the media, power, Print and
//! keysyms, and the apps' shortcuts the portal
//! binds. [`NativeKeys`] reads each press into the session's [`Press`] and hands it to the session's
//! keys; a device key's readout shows the level the step reaches as the press is answered, and
//! settles to the device's if that differs.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tilo_actions::ApiError;
use tilo_session_core::desktop::osd::{Device, DeviceGlyph, Hint, Level, Osd, OsdKind};
use tilo_session_core::desktop::verbs::CHROME_RESOURCE;
use tilo_session_core::super_tap::Ask;
use tilo_session_core::surface::{KeyClaim, ShellSurface, SurfaceKey, SurfaceLayer};
use tilo_ui_base::host_operation::ResourceOperationStart;
use ui::shortcut_table::ShortcutAction;
use ui::winit::keyboard::{Key, NamedKey};
use xkeysym::key as keysyms;

use crate::Shared;
use crate::controls::SessionCommand;
use crate::displays;
use crate::i18n::t;
use crate::keys::{DeviceKey, Invocation, Press, SessionKeys};
use crate::platform::surfaces::ShellGesture;
use crate::services::app_wire::answered;

/// What plays: the audio service's media, whose own controls reach the player in front.
pub const MEDIA: &str = tilo_audio_service::media::MEDIA;
/// The sound: the audio service's, which owns the outputs, the level and the mute.
pub const SOUND: &str = tilo_audio_service::sound::SOUND;
/// The microphone: the audio service's sound resource.
pub const MICROPHONE: &str = SOUND;
/// The radios: the connectivity service's network, which owns airplane mode.
pub const NETWORK: &str = tilo_connectivity_service::NETWORK;
/// This device's input devices, the session's own.
const TOUCHPAD: &str = crate::controls::INPUT_RESOURCE;
/// The keyboard's backlight, the system service's.
pub const KEYBOARD_BACKLIGHT: &str = tilo_system_service::KEYBOARD_BACKLIGHT;
/// The displays: the session's own, their modes and their brightness.
const DISPLAYS: &str = crate::displays::RESOURCE;
/// The machine's power policy, the power service's: what the power key does.
pub const SLEEP: &str = tilo_session_power::SLEEP;
/// The capture studio, whose `screenshot` action the Print key is.
pub(crate) const CAPTURE_STUDIO: &str = crate::captures::resource::RESOURCE;

/// `XF86XK_RFKill` , which the keysym tables predate: laptops send it for the airplane-mode key;
/// `XF86WLAN` is the older spelling.
pub(crate) const KEY_XF86_RFKILL: u32 = 0x1008_ffb5;

/// The app the calculator key opens.
pub use ui::apps::CALCULATOR;

/// How long a key's readout waits for the device to answer it before what it showed stands as it
/// is.
const READOUT_SETTLE: Duration = Duration::from_millis(250);

/// A key's readout whose action the device took and has not answered yet.
#[derive(Debug)]
pub(crate) struct PendingReadout {
    pub(crate) kind: OsdKind,
    /// What the readout showed when the key ran.
    pub(crate) before: Osd,
    pub(crate) at: Instant,
    /// The key moved every display that can be dimmed (Shift on a brightness key).
    pub(crate) all: bool,
}

/// When the readouts a device has not answered yet stop waiting for what it answers: after that,
/// what one showed stands as it is.
pub(crate) fn next_readout_deadline(waiting: &[PendingReadout]) -> Option<Instant> {
    waiting
        .iter()
        .filter_map(|pending| pending.at.checked_add(READOUT_SETTLE))
        .min()
}

/// A key of the device's: the action it runs, whether holding it repeats it, and whether it works
/// on the lock screen (it changes a level and reveals nothing behind the lock).
struct Hardware {
    action: HardwareAction,
    repeats: bool,
    while_locked: bool,
    /// The readout that answers it on screen.
    readout: Option<OsdKind>,
    /// Shift on the key asks for every display, as it does on the brightness key: the invocation
    /// carries `all` .
    shift_all: bool,
    /// The app the key's invocation opens, carried as its `app` argument.
    app: Option<&'static str>,
}

/// What a device key runs: an action of the session's resources, or Print.
#[derive(Clone, Copy)]
enum HardwareAction {
    Resource {
        resource: &'static str,
        action: &'static str,
    },
    /// Print: the capture studio, or the capture a modifier on it takes at once.
    Print,
}

const fn hardware(
    resource: &'static str,
    action: &'static str,
    repeats: bool,
    while_locked: bool,
) -> Hardware {
    Hardware {
        action: HardwareAction::Resource { resource, action },
        repeats,
        while_locked,
        readout: None,
        shift_all: false,
        app: None,
    }
}

impl Hardware {
    const fn reads(mut self, kind: OsdKind) -> Self {
        self.readout = Some(kind);
        self
    }

    /// Shift on it moves every display that can be dimmed.
    const fn together(mut self) -> Self {
        self.shift_all = true;
        self
    }

    /// The key's action opens `app` : what the calculator key opens.
    const fn opening(mut self, app: &'static str) -> Self {
        self.app = Some(app);
        self
    }
}

/// What the Print key asks the capture studio for: the studio itself, the whole display at once
/// with Shift, or the window in front at once with Alt. The studio's own action takes the window in
/// front when nothing is named, and comes up to choose one when nothing is in front.
fn print_invocation(modifiers: tilo_session_core::surface::KeyModifiers) -> Invocation {
    if modifiers.shift {
        return Invocation::new(CAPTURE_STUDIO, "screenshot").with("source", "display");
    }
    if modifiers.alt {
        return Invocation::new(CAPTURE_STUDIO, "screenshot").with("source", "window");
    }
    Invocation::new(CAPTURE_STUDIO, "open").with(
        "mode",
        serde_json::to_value(ui::floating_surface::CaptureStudioProtocolMode::Screenshot)
            .unwrap_or_default(),
    )
}

/// The hardware key `keysym` is, if it is one.
fn classify(keysym: u32) -> Option<Hardware> {
    Some(match keysym {
        keysyms::XF86_AudioRaiseVolume => {
            hardware(SOUND, "volume-up", true, true).reads(OsdKind::Volume)
        }
        keysyms::XF86_AudioLowerVolume => {
            hardware(SOUND, "volume-down", true, true).reads(OsdKind::Volume)
        }
        keysyms::XF86_AudioMute => {
            hardware(SOUND, "toggle-muted", false, true).reads(OsdKind::Volume)
        }
        keysyms::XF86_MonBrightnessUp => hardware(DISPLAYS, "brightness-up", true, true)
            .reads(OsdKind::Brightness)
            .together(),
        keysyms::XF86_MonBrightnessDown => hardware(DISPLAYS, "brightness-down", true, true)
            .reads(OsdKind::Brightness)
            .together(),
        keysyms::XF86_WLAN | KEY_XF86_RFKILL => {
            hardware(NETWORK, "toggle-airplane-mode", false, false).reads(OsdKind::AirplaneMode)
        }
        keysyms::XF86_AudioMicMute => {
            hardware(MICROPHONE, "toggle-input-muted", false, true).reads(OsdKind::Microphone)
        }
        keysyms::XF86_AudioPlay | keysyms::XF86_AudioPause => {
            hardware(MEDIA, "play-pause", false, true).reads(OsdKind::Play)
        }
        keysyms::XF86_AudioNext => hardware(MEDIA, "next", false, true).reads(OsdKind::NextTrack),
        keysyms::XF86_AudioPrev => {
            hardware(MEDIA, "previous", false, true).reads(OsdKind::PreviousTrack)
        }
        keysyms::XF86_AudioStop => hardware(MEDIA, "stop", false, true).reads(OsdKind::Stop),
        keysyms::XF86_TouchpadToggle => hardware(TOUCHPAD, "toggle-touchpad", false, false),
        keysyms::XF86_KbdBrightnessUp => {
            hardware(KEYBOARD_BACKLIGHT, "brighter", true, true).reads(OsdKind::KeyboardBacklight)
        }
        keysyms::XF86_KbdBrightnessDown => {
            hardware(KEYBOARD_BACKLIGHT, "dimmer", true, true).reads(OsdKind::KeyboardBacklight)
        }
        keysyms::XF86_KbdLightOnOff => {
            hardware(KEYBOARD_BACKLIGHT, "toggle", false, true).reads(OsdKind::KeyboardBacklight)
        }
        keysyms::XF86_Display => hardware(DISPLAYS, "next-mode", false, false),
        // The calculator key on a media keyboard opens Calculator, as the launcher's own action
        // does; the lock screen stays shut.
        keysyms::XF86_Calculator => {
            hardware(CHROME_RESOURCE, "open-app", false, false).opening(CALCULATOR)
        }
        // The dedicated sleep key, and the suspend and standby spellings other keyboards send,
        // sleeps the machine whatever the power policy says the power button does; it keeps its key
        // to itself on the lock screen, as suspending from there would.
        keysyms::XF86_Sleep | keysyms::XF86_Suspend | keysyms::XF86_Standby => {
            hardware(SLEEP, "sleep", false, false)
        }
        // The power key works on the lock screen too: a press there that the policy resolves to
        // lock turns the display off instead.
        keysyms::XF86_PowerOff => hardware(SLEEP, "power-key", false, true),
        // The Print key opens the capture studio; Shift takes the whole screen at once and Alt the
        // window in front, as the studio's own actions take them. The lock screen shows no desktop
        // to take.
        keysyms::Print => Hardware {
            action: HardwareAction::Print,
            repeats: false,
            while_locked: false,
            readout: None,
            shift_all: false,
            app: None,
        },
        _ => return None,
    })
}

/// The device key `key` is, as the session's keys take it: its invocation, with the modifiers on
/// it read.
fn device_key(key: &SurfaceKey) -> Option<DeviceKey> {
    let hardware = classify(key.keysym)?;
    let mut invocation = match hardware.action {
        HardwareAction::Resource { resource, action } => Invocation::new(resource, action),
        HardwareAction::Print => print_invocation(key.modifiers),
    };
    if let Some(app) = hardware.app {
        invocation = invocation.with("app", app);
    }
    if hardware.shift_all && key.modifiers.shift {
        invocation = invocation.with("all", true);
    }
    invocation.readout = hardware.readout;
    Some(DeviceKey {
        invocation,
        repeats: hardware.repeats,
        while_locked: hardware.while_locked,
    })
}

/// The virtual terminal `Ctrl+Alt+F1..F12` asks for, or `None` : the function keys line up with the
/// terminals, numbered from 1.
fn virtual_terminal(keysym: u32) -> Option<i32> {
    let vt = match keysym {
        keysyms::F1 => 1,
        keysyms::F2 => 2,
        keysyms::F3 => 3,
        keysyms::F4 => 4,
        keysyms::F5 => 5,
        keysyms::F6 => 6,
        keysyms::F7 => 7,
        keysyms::F8 => 8,
        keysyms::F9 => 9,
        keysyms::F10 => 10,
        keysyms::F11 => 11,
        keysyms::F12 => 12,
        _ => return None,
    };
    Some(vt)
}

/// The session's keys on this device: each press the compositor offers, read into the session's
/// [`Press`], and the virtual terminals, which only a machine the session holds the keyboard of has.
pub(crate) struct NativeKeys {
    pub(crate) keys: SessionKeys,
    /// The apps' shortcuts, which work wherever the keyboard is.
    portal: Option<tilo_portal::global_shortcuts::Shortcuts>,
    /// The commands a press raises that are the session's own rather than a published action's,
    /// such as leaving for a virtual terminal.
    commands: Rc<RefCell<Vec<SessionCommand>>>,
}

impl NativeKeys {
    pub(crate) fn new(
        keys: SessionKeys,
        portal: Option<tilo_portal::global_shortcuts::Shortcuts>,
        commands: Rc<RefCell<Vec<SessionCommand>>>,
    ) -> Self {
        Self {
            keys,
            portal,
            commands,
        }
    }

    /// `key` as the session's keys read it: the toolkit's key, the device key it is and the app
    /// shortcut bound to it.
    pub(crate) fn press(&self, key: &SurfaceKey) -> Press {
        let held = key.modifiers;
        let under_chord = held.ctrl || held.alt || held.logo;
        // The toolkit names no Meta keysym; it is the desktop's key on keyboards that send it.
        let logical = if matches!(key.keysym, keysyms::Meta_L | keysyms::Meta_R) {
            Key::Named(NamedKey::Meta)
        } else {
            tilo_ui_base::keys::chord(
                key.keysym,
                key.text.as_deref(),
                key.latin_keysym,
                under_chord,
            )
            .0
        };
        Press {
            key: logical,
            bare: tilo_ui_base::keys::from_keysym(key.unmodified_keysym, None).0,
            modifiers: held,
            pressed: key.pressed,
            repeat: key.repeat,
            code: key.keycode,
            device: device_key(key),
            app_shortcut: self.portal.as_ref().and_then(|portal| {
                portal.triggered(
                    key.keycode,
                    tilo_portal::trigger::Modifiers {
                        ctrl: held.ctrl,
                        alt: held.alt,
                        shift: held.shift,
                        logo: held.logo,
                    },
                )
            }),
        }
    }
}

impl ShellSurface for NativeKeys {
    fn layers(&self) -> Vec<SurfaceLayer> {
        Vec::new()
    }

    /// The session's keys draw nothing: they take chords and hand the rest on, so no frame is
    /// theirs to ask for.
    fn phase(&self) -> &'static str {
        "the keys"
    }

    fn prepare_frame(&mut self) -> bool {
        false
    }

    fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
        false
    }

    fn pointer_motion(&mut self, _x: f64, _y: f64) {}

    fn pointer_button(&mut self, _button: u32, _pressed: bool) {}

    fn claim_key(&mut self, key: &SurfaceKey, locked: bool, inhibited: bool) -> KeyClaim {
        // Ctrl+Alt+F1..F12 asks for a virtual terminal. On a bare terminal the session holds the
        // keyboard itself, so the kernel never sees the chord: without this, and from a desktop
        // that cannot give the machine back, the person could not leave it for a text console at
        // all. A locked session takes no such chord, as the lock takes no other.
        if !locked
            && key.pressed
            && !key.repeat
            && key.modifiers.ctrl
            && key.modifiers.alt
            && let Some(vt) = virtual_terminal(key.unmodified_keysym)
                .or_else(|| virtual_terminal(key.latin_keysym))
        {
            self.commands
                .borrow_mut()
                .push(SessionCommand::SwitchVt { vt });
            return KeyClaim::Take;
        }
        self.keys.claim(&self.press(key), locked, inhibited)
    }

    fn key(&mut self, key: &SurfaceKey) {
        self.keys.answer(&self.press(key));
    }
}

impl Shared {
    /// What tapping or holding Super alone asked for, as the compositor read it: the search of a
    /// tap, the keys a hold reaches, and those going with the release or the chord that ended it.
    pub(crate) fn follow_super_tap(&self, locked: bool) {
        let asks = {
            let mut tap = self.super_tap.borrow_mut();
            if locked {
                tap.withheld();
            }
            tap.take(Instant::now())
        };
        for ask in asks {
            match ask {
                Ask::Search => {
                    // A tap of Super opens search as its chord does: the word typed straight
                    // after it is the search's field's.
                    self.handle.expect_search();
                    self.invocations
                        .borrow_mut()
                        .push(Invocation::shortcut(ShortcutAction::Search));
                }
                Ask::Hints => {
                    // The guide the person put up themselves (F1) already says every key.
                    if self.shortcut_guide.up() {
                        self.super_tap.borrow_mut().took_hints();
                    } else {
                        self.super_peek
                            .show(self.shortcut_guide.peek(self.peek_shell()));
                    }
                }
                Ask::HintsGone => self.super_peek.hide(),
            }
        }
    }

    /// What the shell holds where the person works: the windows of the shown strip, and the tabs
    /// of the focused one.
    fn peek_shell(&self) -> crate::shell::guide::PeekShell {
        self.handle
            .read(|tree| {
                let strip_id = tree.active_strip_id()?;
                let strip = tree
                    .active_workspace()?
                    .strips
                    .iter()
                    .find(|strip| strip.id == strip_id)?;
                let tabs = tree
                    .active_group_for(strip_id)
                    .and_then(|id| strip.window_groups.iter().find(|group| group.id == id))
                    .map_or(0, |group| group.tabs.len());
                Some(crate::shell::guide::PeekShell {
                    windows: strip.window_groups.len(),
                    tabs,
                })
            })
            .unwrap_or_default()
    }

    /// When a held Super turns into the keys it reaches.
    pub(crate) fn super_tap_deadline(&self) -> Option<Instant> {
        self.super_tap.borrow().deadline()
    }

    /// What the touchpad gestures the desktop took asked, as the chrome's published actions. The
    /// fingers carrying a strip under the tilolang shell are the shell's to scroll: they come back,
    /// each the scroll it is.
    pub(crate) fn follow_gestures(&self) -> Vec<tilo_session_core::surface::Scroll> {
        use tilo_session_core::surface::Scroll;
        let gestures = self.desktop.take_gestures();
        let mut carried = Vec::new();
        let mut invocations = self.invocations.borrow_mut();
        for gesture in gestures {
            invocations.push(match gesture {
                ShellGesture::StepStrip(steps) => {
                    // A finger chose the strip: the change it makes is drawn sliding, not landed
                    // as a chord's would be.
                    tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Gesture);
                    Invocation::new(CHROME_RESOURCE, "step-strip").with("steps", steps)
                }
                // A strip under the fingers is the shell's own drawing, as the strip deck is: the
                // fingers move it here, where the frame is, rather than through a published action
                // that would arrive a pass later. The gesture reports its total toward later
                // windows; the scroll carries what is new since the last report, so the strip
                // follows the fingers rather than against them.
                ShellGesture::StripDrag { travel, began } => {
                    let before = if began { 0.0 } else { self.carried.get() };
                    self.carried.set(travel);
                    let step = travel - before;
                    self.last_step.set(step);
                    carried.push(Scroll::Pixels(step, 0.0));
                    continue;
                }
                ShellGesture::StripDragEnd { .. } => {
                    self.carried.set(0.0);
                    // The lift comes with the hand's last movement on it: the row hears the speed
                    // it let go at in the frame it lifts, where a slow frame between the two
                    // would otherwise read as the hand having stopped.
                    let step = self.last_step.take();
                    if step != 0.0 {
                        carried.push(Scroll::Pixels(step, 0.0));
                    }
                    carried.push(Scroll::Lifted);
                    continue;
                }
                ShellGesture::SwitchWorkspace(delta) => {
                    Invocation::new(CHROME_RESOURCE, "switch-workspace").with("delta", delta)
                }
                ShellGesture::Overview(open) => {
                    Invocation::new(CHROME_RESOURCE, "overview").with("open", open)
                }
            });
        }
        carried
    }

    /// What a secondary press on a window's bar asked, as the action the window's own menu
    /// control runs: the shell draws the window's one menu, so the press opens the same menu the
    /// bar's "…" and Super+F10 open.
    pub(crate) fn follow_window_menus(&self) {
        for (tab, _at) in self.handle.take_window_menus() {
            self.press_window_menu(Some(tab));
        }
    }

    /// Press the window menu's control for `tab` (the window in front when none is named), the
    /// same action a press on the window's "…" runs. A name every window's bar carries is told
    /// apart by where each stands.
    pub(crate) fn press_window_menu(&self, tab: Option<tilo_desktop_model::TabId>) {
        use tilo_session_core::surfaces::PressBy;
        use ui::window_targets::TargetAction;

        let control = crate::shell::WINDOW_MENU_CONTROL;
        let tab = tab.or_else(|| self.handle.focused_tab());
        let area = tab
            .and_then(|tab| self.handle.window_rect(tab))
            .map(|window| (window.x0, window.y0, window.width(), window.height()));
        let pressed = match area {
            Some(area) => self.published.press_inside(control, area).or_else(|_| {
                self.published
                    .press_action(control, TargetAction::Activate, PressBy::Person)
            }),
            None => self
                .published
                .press_action(control, TargetAction::Activate, PressBy::Person),
        };
        if let Err(error) = pressed {
            // A shell that draws no window menu has none to open: the ask says so in the log
            // rather than being swallowed.
            tracing::warn!(%error, "the window in front's menu did not open");
        }
    }

    /// What a window's menu asked of its share with the workspace, as the window shares' own
    /// published actions: the window is shared, or no longer, by its tab.
    pub(crate) fn follow_window_share_asks(&self) {
        self.invocations
            .borrow_mut()
            .extend(crate::window_share::follow_asks(&self.handle));
    }

    /// Run the published actions keys and gestures asked for, through the API every caller uses.
    /// The lock screen withholds the hosted surfaces' actions while it is up; the keys that work
    /// there are the device's own (a level, the power key), and the services publishing those still
    /// run.
    pub(crate) fn run_invocations(
        &self,
        locked: bool,
        look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> bool {
        let invocations = std::mem::take(&mut *self.invocations.borrow_mut());
        let ran = !invocations.is_empty();
        for invocation in invocations {
            // A media key acts on what is live: the newest live resource whose type declares the
            // action it means, through that action, before the player here.
            if invocation.address.resource.as_str() == MEDIA
                && let Some(outcome) = crate::live_list::invoke_media(
                    &self.live.rows,
                    invocation.address.action.as_str(),
                    &mut self.services.borrow_mut(),
                )
            {
                if let Err(error) = outcome {
                    tracing::warn!(?error, "the live resource did not take the media key");
                }
                continue;
            }
            // What the person's key press asked for runs as that press's.
            let outcome = tilo_session_core::surface::handling_press(invocation.press, || {
                self.published
                    .invoke(&invocation.address, &invocation.arguments, look)
            })
            .or_else(|error| {
                if !locked {
                    return Err(error);
                }
                self.services
                    .borrow_mut()
                    .invoke(
                        invocation.address.resource.as_str(),
                        invocation.address.action.as_str(),
                        &invocation.arguments,
                    )
                    .map(|result| result.map(answered))
                    .unwrap_or(Err(error))
            });
            match outcome {
                Ok(started) => {
                    if let Some(kind) = invocation.readout {
                        let all = invocation
                            .arguments
                            .get("all")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        // The press answers on this pass. A device that has not answered yet
                        // still reads the level the key left behind, so the pill shows the level
                        // the step lands on, which the key knows; one that answered reads it.
                        let now = if started == ResourceOperationStart::Accepted {
                            self.predicted(kind, invocation.address.action.as_str())
                        } else {
                            self.reading(kind)
                        };
                        self.show_readout_on(&now, all);
                        if started == ResourceOperationStart::Accepted {
                            // The device has not answered yet: where its answer differs from what
                            // the step lands on, the readout settles to it.
                            self.waiting.borrow_mut().push(PendingReadout {
                                kind,
                                before: now,
                                at: Instant::now(),
                                all,
                            });
                        }
                    }
                }
                Err(error) => {
                    if invocation.readout == Some(OsdKind::Brightness)
                        && Self::says_nothing_to_dim(&error)
                    {
                        self.show_readout(&Osd::Hint(Hint {
                            kind: OsdKind::NoBacklight,
                            on: true,
                            chord: None,
                            name: None,
                        }));
                    }
                    tracing::warn!(
                        ?error,
                        address = %invocation.address.encode(),
                        "nothing carried out a key's action"
                    );
                }
            }
        }
        ran
    }

    /// What a service publishes now, read back from `resource`.
    fn published<T: serde::de::DeserializeOwned>(&self, resource: &str) -> Option<T> {
        self.services.borrow().published(resource)
    }

    /// The readout `kind` shows as the key's `action` lands, before the device answers: the step
    /// the key takes is the session's to know, so the pill says where the press goes rather than
    /// where it found the level.
    fn predicted(&self, kind: OsdKind, action: &str) -> Osd {
        let mut osd = self.reading(kind);
        let Osd::Level(level) = &mut osd else {
            return osd;
        };
        match kind {
            OsdKind::Volume => match action {
                "volume-up" | "volume-down" => {
                    let up = action == "volume-up";
                    level.level = tilo_audio_service::sound::stepped_volume(Some(level.level), up);
                    level.on |= up;
                }
                "toggle-muted" => level.on = !level.on,
                _ => {}
            },
            OsdKind::Brightness => {
                if let "brightness-up" | "brightness-down" = action {
                    level.level = displays::stepped(level.level, action == "brightness-up");
                }
            }
            OsdKind::KeyboardBacklight => {
                let now = self
                    .published::<tilo_system_service::model::KeyboardLight>(KEYBOARD_BACKLIGHT)
                    .as_ref()
                    .and_then(tilo_system_service::model::backlight_of);
                if let Some(light) = now {
                    let next = match action {
                        "brighter" => light.step(true),
                        "dimmer" => light.step(false),
                        "toggle" => light.toggled(),
                        _ => light.level,
                    };
                    if light.max > 0 {
                        level.level = tilo_ui_base::num::f32_of_f64(
                            (f64::from(next) / f64::from(light.max)).clamp(0.0, 1.0),
                        );
                    }
                    level.on = next > 0;
                }
            }
            _ => {}
        }
        osd
    }

    /// The readout of `kind` as the device's own service publishes it now: naming the device it is
    /// about, so the pill says whose level it is.
    pub(crate) fn reading(&self, kind: OsdKind) -> Osd {
        if !kind.has_level() {
            return self.without_level(kind);
        }
        // A brightness key on a machine with no display it can dim: the readout says there is
        // nothing to adjust rather than a level of its own, which would be a zero about no display.
        if kind == OsdKind::Brightness
            && self
                .published::<displays::Reading>(displays::RESOURCE)
                .is_none_or(|reading| Self::dimmable(&reading).is_none())
        {
            return Osd::Hint(Hint {
                kind: OsdKind::NoBacklight,
                on: true,
                chord: None,
                name: None,
            });
        }
        let (level, on, device) = match kind {
            OsdKind::Volume => self
                .published::<tilo_audio_service::sound::Sound>(SOUND)
                .map_or((0.0, true, None), |sound| {
                    let device = sound
                        .outputs
                        .iter()
                        .find(|output| output.chosen)
                        .map(|output| {
                            let name = if output.label.is_empty() {
                                output.name.clone()
                            } else {
                                output.label.clone()
                            };
                            Device::new(name, DeviceGlyph::of_form(output.form_factor.as_deref()))
                        });
                    (sound.volume.unwrap_or(0.0), !sound.muted, device)
                }),
            OsdKind::Brightness => self
                .published::<displays::Reading>(displays::RESOURCE)
                .map_or((0.0, true, None), |reading| {
                    let device = Self::dimmable(&reading)
                        .map(|display| Device::new(display.name.clone(), DeviceGlyph::Display));
                    (reading.brightness().unwrap_or(0.0), true, device)
                }),
            OsdKind::KeyboardBacklight => self
                .published::<tilo_system_service::model::KeyboardLight>(KEYBOARD_BACKLIGHT)
                .map_or((0.0, true, None), |light| {
                    let level = tilo_system_service::model::backlight_of(&light)
                        .map_or(0.0, os_actions::KeyboardBacklight::fraction);
                    let device = Device::new(t("osd-keyboard-name"), DeviceGlyph::Keyboard);
                    (level, level > 0.0, Some(device))
                }),
            _ => (0.0, true, None),
        };
        Osd::Level(Level {
            kind,
            level,
            on,
            device,
        })
    }

    /// The readout of a key whose action is on or off, as the services publish it now: the pill
    /// shows what the key turned on or off, not a level.
    fn without_level(&self, kind: OsdKind) -> Osd {
        let on = match kind {
            OsdKind::Microphone => self
                .published::<tilo_audio_service::sound::Sound>(SOUND)
                .is_none_or(|sound| !sound.input_muted),
            OsdKind::AirplaneMode => self
                .published::<tilo_connectivity_service::model::Network>(NETWORK)
                .is_some_and(|network| network.airplane_mode),
            _ => true,
        };
        // A transport readout names the song it is about, read from the one now-playing reading
        // every surface shows. Going to the next or the previous song names no song: which one
        // plays is not read yet.
        let name = matches!(kind, OsdKind::Play | OsdKind::Pause)
            .then(|| {
                self.readings
                    .borrow()
                    .playing()
                    .map(|playing| playing.title)
            })
            .flatten();
        Osd::Hint(Hint {
            kind,
            on,
            chord: None,
            name,
        })
    }

    /// The display a brightness key is about: the one the person works on when it can be dimmed,
    /// else the first one that can ([`displays::Reading::brightness`]).
    fn dimmable(reading: &displays::Reading) -> Option<&displays::Display> {
        reading
            .focused
            .as_deref()
            .and_then(|focused| {
                reading
                    .displays
                    .iter()
                    .find(|display| display.connector == focused && display.brightness.is_some())
            })
            .or_else(|| {
                reading
                    .displays
                    .iter()
                    .find(|display| display.brightness.is_some())
            })
    }

    /// Show the readouts a device answered since the key was pressed, where it left them: the level
    /// a person sees is the one their key produced, not the one before it.
    pub(crate) fn show_answered_readouts(&self) {
        let waiting = std::mem::take(&mut *self.waiting.borrow_mut());
        let now = Instant::now();
        let mut unanswered = Vec::new();
        for pending in waiting {
            let answered = self.reading(pending.kind);
            if answered != pending.before {
                self.show_readout_on(&answered, pending.all);
            } else if now.saturating_duration_since(pending.at) < READOUT_SETTLE {
                unanswered.push(pending);
            }
        }
        *self.waiting.borrow_mut() = unanswered;
    }

    /// Whether `error` is the session saying that no display here can be dimmed.
    fn says_nothing_to_dim(error: &ApiError) -> bool {
        matches!(error, ApiError::Unavailable { code, .. } if code == "no-backlight")
    }

    /// The shell's link to its device's daemon: while the session asks for a new one, the shell
    /// says so over the desktop it keeps showing, and the readout goes a moment after the link is
    /// back.
    #[cfg(unix)]
    pub(crate) fn follow_daemon_link(&self) {
        let Some(link) = &self.link else {
            return;
        };
        let said = match link.link_status() {
            runtime_collab::ShellLink::Linked => return,
            runtime_collab::ShellLink::Reconnecting => crate::i18n::t("daemon-reconnecting"),
            runtime_collab::ShellLink::Unreachable { why }
                if why == runtime_collab::wire::shell::SIGN_IN_AGAIN =>
            {
                crate::i18n::t("daemon-sign-in-again")
            }
            runtime_collab::ShellLink::Unreachable { why } => {
                tracing::debug!(%why, "the device's daemon is not answering for a shell link");
                crate::i18n::t("daemon-unreachable")
            }
        };
        // It stands while it waits: each pass shows it again, and it goes when no pass does.
        self.show_readout(&Osd::Hint(Hint {
            kind: OsdKind::Daemon,
            on: true,
            chord: None,
            name: Some(said),
        }));
    }

    /// Show `osd` through the readout's published action, on the display the person works on: the
    /// readout answers there, over whatever that display shows, including the lock.
    pub(crate) fn show_readout(&self, osd: &Osd) {
        self.show_readout_on(osd, false);
    }

    /// Show `osd` on the displays it is about and on the one the person works on: a brightness
    /// key's readout shows on the display it dimmed, or with `all` (Shift) on every display it
    /// moved.
    fn show_readout_on(&self, osd: &Osd, all: bool) {
        let displays = self
            .services
            .borrow()
            .read(displays::RESOURCE)
            .and_then(|reading| {
                serde_json::from_value::<displays::Reading>(reading)
                    .inspect_err(|error| {
                        tracing::warn!(%error, "the displays service's reading does not read back");
                    })
                    .ok()
            })
            .map_or_else(Vec::new, |reading| {
                Self::answering(osd.kind(), all, &reading)
            });
        // The shell draws the readout from its own resource.
        self.osd
            .borrow_mut()
            .show(crate::shell::osd::readout_of(osd, displays));
    }

    /// The displays a readout of `kind` shows on, by connector: those whose brightness the key
    /// moved (every one that can be dimmed, with `all`), then the one the person works on.
    fn answering(kind: OsdKind, all: bool, reading: &displays::Reading) -> Vec<String> {
        let mut on: Vec<String> = Vec::new();
        if kind == OsdKind::Brightness {
            if all {
                on.extend(
                    reading
                        .displays
                        .iter()
                        .filter(|display| display.brightness.is_some())
                        .map(|display| display.connector.clone()),
                );
            } else if let Some(display) = Self::dimmable(reading) {
                on.push(display.connector.clone());
            }
        }
        if let Some(focused) = &reading.focused
            && !on.contains(focused)
        {
            on.push(focused.clone());
        }
        on
    }
}
