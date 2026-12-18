//! libinput devices: configured as they arrive, their events shaped by the person's settings before
//! the compositor routes them.
//! Each device gets the plan [`input_config::plan_for`] decides when it is added and again whenever
//! the configuration changes. Key edges pass the accessibility filters ([`AccessKeys`]); tablet
//! tools are mapped by their tablet's own settings ([`super::tablet`]).
//! Tablet pads go to the client of the focused surface when it takes them ([`State::pad_input`]). A
//! pad button the person mapped to a shortcut presses that shortcut wherever the focus is, as GNOME
//! does, and the client never sees it; a ring or strip no client takes scrolls.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use smithay::backend::input::{
    Event as _, InputEvent as DeviceEvent, TabletToolEvent, TabletToolType,
};
use smithay::backend::libinput::LibinputInputBackend;
use smithay::input::keyboard::xkb;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{LoopHandle, RegistrationToken};
use smithay::reexports::input::{
    AccelProfile, ClickMethod as LibinputClickMethod, Device, DeviceCapability,
    ScrollMethod as LibinputScrollMethod, SendEventsMode,
};
use smithay::utils::{Logical, Size};
use smithay::wayland::tablet_manager::{
    TabletDescriptor, TabletPadDescriptor, TabletPadGroupDescriptor,
};

use settings_store::hardware::{PadDial, PadDialAction, input_device_key};

use super::access_keys::AccessKeys;
use super::input_config::{
    self, ClickMethod, ConfigurableDevice, DeviceCaps, DevicePlan, InputConfig, ScrollMethod,
    SendEvents,
};
use super::tablet::{
    ButtonOutcome, EraserRoute, KeyChord, TabletConfig, apply_pressure_curve, chord_keycodes,
    dial_chord, eraser_route, map_tablet_position, pen_target, shape_normalised, stylus_button,
};
use crate::LoopData;
use crate::input::{InputEvent, PadAction, TabletEvent, TabletPadEvent, TabletPhase};
use crate::state::State;
use tilo_session_surface::surface::Scroll;

/// An output as a tablet maps onto it: connector, position, logical size.
type OutputRect = (String, (i32, i32), (u32, u32));

/// Resolution used to normalise libinput's absolute tablet position.
const NORMALISE: i32 = 1 << 16;

/// The seat's input devices and what shapes their events.
pub(super) struct Input {
    config: InputConfig,
    devices: Vec<Device>,
    access: AccessKeys,
    /// The assists' timer (a mouse-keys glide, a slow key, automatic switch scanning), while one is
    /// armed.
    ticker: Option<RegistrationToken>,
    /// The keymap shortcut chords are typed on, and the layout it was compiled for.
    keymap: Option<(crate::config::KeyboardLayout, xkb::Keymap)>,
    /// Pad rings and strips turned into scroll steps.
    dials: super::input_source::DialSteps,
    pads: Vec<Pad>,
    /// The keyboard that typed last, by its identity: whose source list a switch of input source
    /// picks from.
    active_keyboard: Option<String>,
    /// The devices and that keyboard, as published for Settings and the session.
    published: PublishedInputs,
}

/// A tablet pad as clients are told about it, and the mode its groups are in.
struct Pad {
    device: Device,
    event: TabletPadEvent,
    modes: Vec<u32>,
}

impl Input {
    pub(super) fn new(config: InputConfig) -> Self {
        Self {
            config,
            devices: Vec::new(),
            access: AccessKeys::default(),
            ticker: None,
            keymap: None,
            dials: super::input_source::DialSteps::default(),
            pads: Vec::new(),
            active_keyboard: None,
            published: PublishedInputs::default(),
        }
    }

    /// Take the person's typing and pointing assists, returning the events that switching one off
    /// releases.
    pub(super) fn set_assists(
        &mut self,
        assists: &crate::Assists,
        now: Instant,
    ) -> Vec<InputEvent> {
        self.access.configure(assists, now)
    }

    /// Take a new configuration and apply it to every attached device.
    pub(super) fn set_config(&mut self, config: InputConfig) {
        self.config = config;
        input_config::reconfigure_all(&self.config, &mut self.devices);
    }
}

/// The attached devices and the keyboard that typed last, published in the private runtime
/// directory: which keyboards are attached decides whose source list a switch of input source picks
/// from ([`settings_store::keyboard_sources::active_scope`]).
#[derive(Default)]
struct PublishedInputs {
    snapshot: Option<settings_store::hardware::InputHardwareSnapshot>,
    /// This process's snapshot lease, looked for once.
    publisher: Option<(u32, u64)>,
    lease_looked_for: bool,
}

impl PublishedInputs {
    /// Publish `devices` and the keyboard typed on last, when either changed.
    fn refresh(&mut self, devices: &[Device], active: Option<&str>) {
        if !self.lease_looked_for {
            self.lease_looked_for = true;
            self.publisher = settings_store::hardware::publisher_identity().ok();
            if self.publisher.is_none() {
                tracing::debug!("no snapshot lease: Settings cannot read these input devices");
            }
        }
        let (publisher_pid, publisher_start_ticks) = self.publisher.unwrap_or_default();
        let mut entries: Vec<settings_store::hardware::InputDeviceSnapshot> = devices
            .iter()
            .map(|device| {
                let kind = device_caps(device).kind();
                let pad = (kind == settings_store::hardware::InputDeviceKind::TabletPad)
                    .then(|| pad_controls(device));
                settings_store::hardware::InputDeviceSnapshot {
                    key: input_device_key(device.id_vendor(), device.id_product(), device.name()),
                    name: device.name().to_owned(),
                    kind,
                    pad_buttons: pad.as_ref().map_or(0, |pad| pad.buttons),
                    pad_rings: pad
                        .as_ref()
                        .map(|pad| pad.rings.clone())
                        .unwrap_or_default(),
                    pad_strips: pad
                        .as_ref()
                        .map(|pad| pad.strips.clone())
                        .unwrap_or_default(),
                    pad_mode_buttons: pad
                        .as_ref()
                        .map(|pad| pad.mode_buttons.clone())
                        .unwrap_or_default(),
                    physical_device: physical_device(device),
                }
            })
            .collect();
        // Identical keyboards share preferences, but plugging in another one
        // must change the snapshot. Merge only interfaces of the same device.
        entries.sort_by(|left, right| {
            left.key
                .cmp(&right.key)
                .then_with(|| left.physical_device.cmp(&right.physical_device))
        });
        entries.dedup_by(|left, right| {
            !left.physical_device.is_empty()
                && left.key == right.key
                && left.physical_device == right.physical_device
        });
        let snapshot = settings_store::hardware::InputHardwareSnapshot {
            publisher_pid,
            publisher_start_ticks,
            devices: entries,
            active_keyboard: active.map(str::to_owned),
        };
        if self.snapshot.as_ref() == Some(&snapshot) {
            return;
        }
        if self.publisher.is_some()
            && let Err(error) = snapshot.save()
        {
            tracing::debug!(%error, "the input devices were not published for Settings");
        }
        self.snapshot = Some(snapshot);
    }
}

/// The identity of the keyboard `event` came from, when it came from one.
fn typed_on(event: &DeviceEvent<LibinputInputBackend>) -> Option<String> {
    let DeviceEvent::Keyboard { event } = event else {
        return None;
    };
    let device = event.device();
    Some(input_device_key(
        device.id_vendor(),
        device.id_product(),
        device.name(),
    ))
}

/// How far one ring or strip step scrolls, in logical pixels (a wheel notch).
const DIAL_SCROLL: f64 = 15.0;

/// Route one tablet pad event. `mode` is the mode group of the control and its mode, as libinput
/// reports it with every event.
pub(super) fn dispatch_pad(
    input: &Rc<RefCell<Input>>,
    device: &Device,
    action: PadAction,
    mode: (u32, u32),
    state: &mut State,
) {
    let layout = state.keyboard.clone();
    let (switched, event, chord, steps, dial) = {
        let mut this = input.borrow_mut();
        let this = &mut *this;
        // The button the pad's settings pick for its map reaches no app: it holds the map up.
        let action = map_button_action(
            action,
            this.pad_config(device)
                .and_then(|config| config.pad_map_button),
        );
        let Some(pad) = this.pads.iter_mut().find(|pad| &pad.device == device) else {
            return;
        };
        let (group, mode) = mode;
        let switched = match usize::try_from(group)
            .ok()
            .and_then(|index| pad.modes.get_mut(index))
        {
            Some(current) if *current != mode => {
                *current = mode;
                Some(PadAction::Mode { group, mode })
            }
            _ => None,
        }
        .map(|switch| pad.event(switch));
        let event = pad.event(action);
        let chord = match action {
            PadAction::Button { button, pressed } => this.pad_chord(device, button).map(|chord| {
                if pressed {
                    this.chord(&chord, layout.as_ref())
                } else {
                    Vec::new()
                }
            }),
            _ => None,
        };
        // What the ring or strip does in the mode its group is in now.
        let dial_action = match action {
            PadAction::Ring { ring, .. } => PadDial::Ring(ring),
            PadAction::Strip { strip, .. } => PadDial::Strip(strip),
            _ => PadDial::Ring(0),
        };
        let dial_action = match action {
            PadAction::Ring { .. } | PadAction::Strip { .. } => this
                .pad_config(device)
                .map_or_else(PadDialAction::default, |config| {
                    config.dial_action(dial_action, mode)
                }),
            _ => PadDialAction::Nothing,
        };
        // Followed even while a client takes the control, so a scroll starts afresh where it is.
        let steps = this.dials.steps(&action);
        let scroll = (dial_action == PadDialAction::Scroll)
            .then(|| f64::from(steps) * DIAL_SCROLL * this.config.scroll_speed);
        // One chord per whole step: Ctrl+= zooms, ] grows the brush, and the volume and
        // brightness keys step those as the keyboard's own do.
        let typed = match dial_chord(dial_action, steps > 0) {
            Some(chord) if steps != 0 => {
                let once = this.chord(&chord, layout.as_ref());
                let mut keys =
                    Vec::with_capacity(once.len().saturating_mul(steps.unsigned_abs() as usize));
                for _ in 0..steps.unsigned_abs() {
                    keys.extend(once.iter().cloned());
                }
                keys
            }
            _ => Vec::new(),
        };
        let scroll = if steps != 0 { scroll } else { None };
        (switched, event, chord, scroll, typed)
    };
    if let Some(switched) = switched {
        state.pad_input(&switched);
    }
    if let Some(chord) = chord {
        // The press typed the shortcut; its release goes nowhere.
        for key in chord {
            state.handle_input(key);
        }
        return;
    }
    if state.pad_input(&event) {
        return;
    }
    for key in dial {
        state.handle_input(key);
    }
    if let Some(vertical) = steps {
        state.handle_input(InputEvent::PointerAxis(Scroll::Pixels(0.0, vertical)));
    }
}

/// What `action` is on a pad whose settings pick `map_button` to show its map: a press or release of
/// that button holds the map up or lets it go, and every other action is itself.
fn map_button_action(action: PadAction, map_button: Option<u32>) -> PadAction {
    match action {
        PadAction::Button { button, pressed } if map_button == Some(button) => PadAction::ShowMap {
            button,
            held: pressed,
        },
        other => other,
    }
}

impl Pad {
    fn event(&self, action: PadAction) -> TabletPadEvent {
        TabletPadEvent {
            action,
            ..self.event.clone()
        }
    }
}

/// A pad's controls as libinput reports them, before they are grouped.
struct PadControls {
    buttons: u32,
    rings: u32,
    strips: u32,
    groups: Vec<TabletPadGroupDescriptor>,
    /// The mode each group is in, in group order.
    modes: Vec<u32>,
}

/// The controls of the pad `device`, as libinput reports them.
fn read_controls(device: &Device) -> PadControls {
    let count = |n: i32| u32::try_from(n).unwrap_or(0);
    let buttons = count(device.tablet_pad_number_of_buttons());
    let rings = count(device.tablet_pad_number_of_rings());
    let strips = count(device.tablet_pad_number_of_strips());
    let mut modes = Vec::new();
    let groups = (0..count(device.tablet_pad_number_of_mode_groups()))
        .filter_map(|index| device.tablet_pad_mode_group(index))
        .map(|group| {
            modes.push(group.mode());
            TabletPadGroupDescriptor {
                buttons: (0..buttons).filter(|&b| group.has_button(b)).collect(),
                rings: (0..rings).filter(|&r| group.has_ring(r)).collect(),
                strips: (0..strips).filter(|&s| group.has_strip(s)).collect(),
                modes: group.number_of_modes(),
            }
        })
        .collect();
    PadControls {
        buttons,
        rings,
        strips,
        groups,
        modes,
    }
}

/// What Settings offers of a pad's controls: its buttons, the modes each of its rings and strips
/// switches between, and the buttons that switch them.
#[derive(Default, Debug, PartialEq, Eq)]
struct PadOffering {
    buttons: u32,
    rings: Vec<u32>,
    strips: Vec<u32>,
    mode_buttons: Vec<u32>,
}

/// What `controls` offer a pane: every ring and strip in the mode group that holds it, and every
/// button that is in no group's buttons, which libinput's mode switch buttons are.
fn offering(controls: &PadControls) -> PadOffering {
    let modes_of = |index: u32, ring: bool| {
        controls
            .groups
            .iter()
            .find(|group| {
                if ring {
                    group.rings.contains(&index)
                } else {
                    group.strips.contains(&index)
                }
            })
            .map_or(1, |group| group.modes.max(1))
    };
    PadOffering {
        buttons: controls.buttons,
        rings: (0..controls.rings)
            .map(|ring| modes_of(ring, true))
            .collect(),
        strips: (0..controls.strips)
            .map(|strip| modes_of(strip, false))
            .collect(),
        mode_buttons: (0..controls.buttons)
            .filter(|button| {
                !controls
                    .groups
                    .iter()
                    .any(|group| group.buttons.contains(button))
            })
            .collect(),
    }
}

/// A pad's buttons, rings and strips in libinput's mode groups, and the mode each group is in.
fn pad_layout(device: &Device) -> (TabletPadDescriptor, Vec<u32>) {
    let controls = read_controls(device);
    let identity = TabletDescriptor::from(device);
    let pad = TabletPadDescriptor {
        name: identity.name,
        syspath: identity.syspath,
        buttons: controls.buttons,
        groups: controls.groups,
    };
    (pad, controls.modes)
}

/// What Settings offers of the pad `device`, read from the same libinput queries as the pad's
/// clients are told about.
fn pad_controls(device: &Device) -> PadOffering {
    offering(&read_controls(device))
}

/// The physical device `device` is part of: its path in the system without the input node and
/// event node under it, which a drawing tablet's pen and pad share.
fn physical_device(device: &Device) -> String {
    use smithay::backend::input::Device as _;
    device
        .syspath()
        .as_deref()
        .and_then(std::path::Path::parent)
        .and_then(std::path::Path::parent)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Input {
    /// Whether one of the attached devices is a touchscreen.
    fn has_touchscreen(&self) -> bool {
        self.devices
            .iter()
            .any(|device| device.has_capability(DeviceCapability::Touch))
    }

    /// A new pad: clients are told about it, attached to the pen tablet of its device group (the
    /// pad itself when that tablet is not known).
    fn add_pad(&mut self, device: &Device) -> Vec<InputEvent> {
        let (pad, modes) = pad_layout(device);
        let group = device.device_group();
        let tablet = self
            .devices
            .iter()
            .find(|known| {
                known.has_capability(DeviceCapability::TabletTool) && known.device_group() == group
            })
            .map_or_else(|| TabletDescriptor::from(device), TabletDescriptor::from);
        let pad = Pad {
            device: device.clone(),
            event: TabletPadEvent {
                pad,
                tablet,
                action: PadAction::Added,
            },
            modes,
        };
        let mut events = vec![InputEvent::TabletPad(pad.event.clone())];
        events.extend(
            (0_u32..)
                .zip(&pad.modes)
                .filter(|(_, mode)| **mode != 0)
                .map(|(group, &mode)| {
                    InputEvent::TabletPad(pad.event(PadAction::Mode { group, mode }))
                }),
        );
        self.pads.push(pad);
        events
    }

    /// A pad unplugged: clients are told.
    fn remove_pad(&mut self, device: &Device) -> Vec<InputEvent> {
        let Some(index) = self.pads.iter().position(|pad| &pad.device == device) else {
            return Vec::new();
        };
        let pad = self.pads.swap_remove(index);
        vec![InputEvent::TabletPad(pad.event(PadAction::Removed))]
    }

    /// The settings of the tablet `device` is part of.
    fn pad_config(&self, device: &Device) -> Option<&TabletConfig> {
        let key = input_device_key(device.id_vendor(), device.id_product(), device.name());
        // A pad is its own libinput device; its tablet's settings are found by the pad's name, else
        // by the tablet's model.
        let model = format!("{:04x}:{:04x}:", device.id_vendor(), device.id_product());
        self.config.tablets.get(&key).or_else(|| {
            self.config
                .tablets
                .iter()
                .find(|(known, _)| known.starts_with(&model))
                .map(|(_, config)| config)
        })
    }

    /// The chord a pad button is mapped to in its tablet's settings.
    fn pad_chord(&self, device: &Device, button: u32) -> Option<KeyChord> {
        self.pad_config(device)
            .and_then(|config| super::tablet::pad_button(config, button))
            .cloned()
    }
}

/// Route one libinput event.
pub(super) fn dispatch(
    input: &Rc<RefCell<Input>>,
    handle: &LoopHandle<'static, LoopData>,
    event: DeviceEvent<LibinputInputBackend>,
    state: &mut State,
    extent: Size<i32, Logical>,
) {
    let typed_on = typed_on(&event);
    // When the device says the key changed: a press made before a sheet came up keeps its own
    // instant, though the loop routes it after the sheet opened.
    let at = match &event {
        DeviceEvent::Keyboard { event } => State::instant_at(event.time_msec()),
        _ => Instant::now(),
    };
    let events = {
        let mut this = input.borrow_mut();
        let this = &mut *this;
        let events = match event {
            DeviceEvent::DeviceAdded { mut device } => {
                input_config::configure(&this.config, &mut device);
                let pad = if device.has_capability(DeviceCapability::TabletPad) {
                    this.add_pad(&device)
                } else {
                    Vec::new()
                };
                this.devices.push(device);
                // The on-screen keyboard runs wherever the machine can be typed on by touching it,
                // so a tap into a field never waits for a keyboard process to start.
                state.note_touchscreen(this.has_touchscreen());
                this.published
                    .refresh(&this.devices, this.active_keyboard.as_deref());
                pad
            }
            DeviceEvent::DeviceRemoved { device } => {
                this.devices.retain(|known| known != &device);
                state.note_touchscreen(this.has_touchscreen());
                this.published
                    .refresh(&this.devices, this.active_keyboard.as_deref());
                this.remove_pad(&device)
            }
            DeviceEvent::TabletToolAxis { event } => {
                this.tablet(&event, TabletPhase::Motion, state)
            }
            DeviceEvent::TabletToolProximity { event } => {
                use smithay::backend::input::{ProximityState, TabletToolProximityEvent};
                let phase = match TabletToolProximityEvent::state(&event) {
                    ProximityState::In => TabletPhase::ProximityIn,
                    ProximityState::Out => TabletPhase::ProximityOut,
                };
                this.tablet(&event, phase, state)
            }
            DeviceEvent::TabletToolTip { event } => {
                use smithay::backend::input::{TabletToolTipEvent, TabletToolTipState};
                let phase = match TabletToolTipEvent::tip_state(&event) {
                    TabletToolTipState::Down => TabletPhase::TipDown,
                    TabletToolTipState::Up => TabletPhase::TipUp,
                };
                this.tablet(&event, phase, state)
            }
            DeviceEvent::TabletToolButton { event } => {
                use smithay::backend::input::{ButtonState, TabletToolButtonEvent};
                let phase = TabletPhase::Button {
                    button: TabletToolButtonEvent::button(&event),
                    pressed: TabletToolButtonEvent::button_state(&event) == ButtonState::Pressed,
                };
                this.tablet(&event, phase, state)
            }
            DeviceEvent::TouchDown { event } => {
                let (x, y) = touch_position(&event, state);
                vec![InputEvent::TouchDown {
                    slot: touch_slot(&event),
                    x,
                    y,
                }]
            }
            DeviceEvent::TouchMotion { event } => {
                let (x, y) = touch_position(&event, state);
                vec![InputEvent::TouchMotion {
                    slot: touch_slot(&event),
                    x,
                    y,
                }]
            }
            other => InputEvent::from_device(other, extent)
                .map(|event| match event {
                    // libinput has no scroll speed; the compositor scales.
                    InputEvent::PointerAxis(scroll) => {
                        vec![InputEvent::PointerAxis(
                            scroll.scaled(this.config.scroll_speed),
                        )]
                    }
                    event => this.access.filter(event, Instant::now()),
                })
                .unwrap_or_default(),
        };
        if let Some(key) = typed_on
            && this.active_keyboard.as_deref() != Some(key.as_str())
        {
            this.active_keyboard = Some(key);
            this.published
                .refresh(&this.devices, this.active_keyboard.as_deref());
        }
        events
    };
    for event in events {
        state.note_typing(&event, Instant::now());
        state.handle_input_at(event, at);
    }
    show_alert(input, state, Instant::now());
    arm_ticker(input, handle);
}

/// Flash the outputs if the assists dropped a press as contact bounce.
pub(super) fn show_alert(input: &Rc<RefCell<Input>>, state: &mut State, now: Instant) {
    if input.borrow_mut().access.take_alert() {
        crate::a11y::flash_all(state, now);
        state.mark_redraw_all(tilo_frame_metrics::paint_reason::INPUT);
    }
}

/// A touch's place in the logical layout: on the touchscreen's own output (see
/// [`super::touch_map`]).
fn touch_position<E>(event: &E, state: &State) -> (f64, f64)
where
    E: smithay::backend::input::AbsolutePositionEvent<LibinputInputBackend>,
{
    // Normalised to the panel, at a resolution far finer than any output.
    const SCALE: i32 = 1 << 16;
    use super::touch_map::{TouchOutput, calibrate_touch_position, touch_output_for_name};
    let outputs: Vec<(
        String,
        smithay::utils::Rectangle<i32, Logical>,
        smithay::utils::Transform,
    )> = state
        .space
        .outputs()
        .filter_map(|output| {
            let geometry = state.space.output_geometry(output)?;
            Some((output.name(), geometry, output.current_transform()))
        })
        .collect();
    let device = event.device();
    let named = device.output_name();
    let Some(output) = touch_output_for_name(
        outputs
            .iter()
            .map(|(name, geometry, transform)| TouchOutput {
                connector_name: name.rsplit('/').next().unwrap_or(name),
                key: name,
                position: (geometry.loc.x, geometry.loc.y),
                size: (geometry.size.w, geometry.size.h),
                transform: *transform,
            }),
        named,
    ) else {
        return (0.0, 0.0);
    };
    calibrate_touch_position(
        output,
        event.x_transformed(SCALE) / f64::from(SCALE),
        event.y_transformed(SCALE) / f64::from(SCALE),
    )
}

/// A touch's slot number.
fn touch_slot<E>(event: &E) -> u32
where
    E: smithay::backend::input::TouchEvent<LibinputInputBackend>,
{
    crate::input::touch_slot(event.slot())
}

/// Keep the assists' timer armed while they owe anything: a mouse-keys glide, a held slow key, the
/// focus walking on by itself.
pub(super) fn arm_ticker(input: &Rc<RefCell<Input>>, handle: &LoopHandle<'static, LoopData>) {
    let mut this = input.borrow_mut();
    if this.ticker.is_some() {
        return;
    }
    let Some(deadline) = this.access.next_deadline() else {
        return;
    };
    let ticking = Rc::clone(input);
    let token = handle.insert_source(Timer::from_deadline(deadline), move |now, (), data| {
        let mut this = ticking.borrow_mut();
        for event in this.access.tick(now) {
            data.state.note_typing(&event, now);
            data.state.handle_input(event);
        }
        if this.access.take_alert() {
            crate::a11y::flash_all(&data.state, now);
            data.state
                .mark_redraw_all(tilo_frame_metrics::paint_reason::INPUT);
        }
        if let Some(next) = this.access.next_deadline() {
            TimeoutAction::ToInstant(next)
        } else {
            this.ticker = None;
            TimeoutAction::Drop
        }
    });
    match token {
        Ok(token) => this.ticker = Some(token),
        Err(error) => tracing::warn!(?error, "accessibility assists: timer not armed"),
    }
}

impl Input {
    /// A tablet tool event shaped by its tablet's settings, plus the keys of a shortcut a remapped
    /// button or eraser presses.
    fn tablet<E: TabletToolEvent<LibinputInputBackend>>(
        &mut self,
        event: &E,
        phase: TabletPhase,
        state: &State,
    ) -> Vec<InputEvent> {
        let device = event.device();
        let key = input_device_key(device.id_vendor(), device.id_product(), device.name());
        let config = self.config.tablets.get(&key).cloned().unwrap_or_default();
        let outputs: Vec<OutputRect> = state
            .space
            .outputs()
            .filter_map(|output| {
                let geometry = state.space.output_geometry(output)?;
                let size = (
                    u32::try_from(geometry.size.w).ok()?,
                    u32::try_from(geometry.size.h).ok()?,
                );
                Some((output.name(), (geometry.loc.x, geometry.loc.y), size))
            })
            .collect();
        let Some(target) = pen_target(
            outputs
                .iter()
                .map(|(name, position, size)| (name.as_str(), name.as_str(), *position, *size)),
            config.output.as_deref(),
        ) else {
            return Vec::new();
        };
        let normalised = shape_normalised(
            (
                event.x_transformed(NORMALISE) / f64::from(NORMALISE),
                event.y_transformed(NORMALISE) / f64::from(NORMALISE),
            ),
            device.size(),
            target,
            config.keep_aspect,
            config.left_handed,
        );
        let (x, y) = map_tablet_position(normalised, target);
        let mut shaped = TabletEvent::from_tool(event, phase);
        shaped.x = x;
        shaped.y = y;
        shaped.pressure = apply_pressure_curve(config.pressure_curve, event.pressure());
        self.remap(shaped, &config, state.keyboard.as_ref())
    }

    /// Apply the tablet's button and eraser mapping; shortcut chords type on `layout` .
    fn remap(
        &mut self,
        mut event: TabletEvent,
        config: &TabletConfig,
        layout: Option<&crate::config::KeyboardLayout>,
    ) -> Vec<InputEvent> {
        let mut chord = None;
        if event.tool.tool_type == TabletToolType::Eraser {
            match eraser_route(config) {
                EraserRoute::Native => {}
                EraserRoute::Pointer(button) => {
                    event.as_pointer = true;
                    event.tip_button = Some(button);
                }
                EraserRoute::Shortcut(shortcut) => {
                    event.as_pointer = true;
                    event.tip_button = None;
                    if event.phase == TabletPhase::TipDown {
                        chord = Some(shortcut);
                    }
                }
            }
        }
        if let TabletPhase::Button { button, pressed } = event.phase {
            match stylus_button(config, button) {
                ButtonOutcome::Button(code) => {
                    event.phase = TabletPhase::Button {
                        button: code,
                        pressed,
                    };
                }
                ButtonOutcome::Shortcut(shortcut) => {
                    // The chord runs on the press; the release is the button's own and goes
                    // nowhere.
                    event.phase = TabletPhase::Motion;
                    if pressed {
                        chord = Some(shortcut);
                    }
                }
                ButtonOutcome::Ignore => event.phase = TabletPhase::Motion,
            }
        }
        let mut events = vec![InputEvent::Tablet(event)];
        if let Some(chord) = chord {
            events.extend(self.chord(&chord, layout));
        }
        events
    }

    /// The key events that type `chord` : modifiers down, the key down and up, modifiers up in
    /// reverse.
    fn chord(
        &mut self,
        chord: &KeyChord,
        layout: Option<&crate::config::KeyboardLayout>,
    ) -> Vec<InputEvent> {
        // A shortcut types on the layout the person chose, and on US until settings reach the
        // compositor; an empty name is xkb's own US because the keymap reads none from the
        // environment.
        let layout = layout.cloned().unwrap_or_default();
        if self
            .keymap
            .as_ref()
            .is_none_or(|(compiled_for, _)| *compiled_for != layout)
        {
            self.keymap = compile_keymap(&layout).map(|keymap| (layout.clone(), keymap));
        }
        let keymap = self.keymap.as_ref().map(|(_, keymap)| keymap);
        let Some(codes) = chord_keycodes(chord, |ch| {
            keymap.and_then(|keymap| char_keycode(keymap, ch))
        }) else {
            tracing::debug!(?chord, "tablet: shortcut has no key on this layout");
            return Vec::new();
        };
        let down = codes.iter().map(|&keycode| InputEvent::Key {
            keycode,
            pressed: true,
        });
        let up = codes.iter().rev().map(|&keycode| InputEvent::Key {
            keycode,
            pressed: false,
        });
        down.chain(up).collect()
    }
}

/// The keymap `layout` compiles. Every name is stated and the context reads none from the
/// environment, so the machine's own layout and options (`XKB_DEFAULT_*`) cannot decide what a
/// shortcut types.
fn compile_keymap(layout: &crate::config::KeyboardLayout) -> Option<xkb::Keymap> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_ENVIRONMENT_NAMES);
    xkb::Keymap::new_from_names(
        &context,
        "evdev",
        layout.model.as_str(),
        layout.layout.as_str(),
        layout.variant.as_str(),
        Some(layout.options.clone()),
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
}

/// The evdev keycode of the key typing `ch` on its first level.
fn char_keycode(keymap: &xkb::Keymap, ch: char) -> Option<u32> {
    let (min, max) = (keymap.min_keycode().raw(), keymap.max_keycode().raw());
    (min..=max).find_map(|raw| {
        let syms = keymap.key_get_syms_by_level(xkb::Keycode::new(raw), 0, 0);
        syms.iter()
            .any(|sym| sym.key_char() == Some(ch))
            .then(|| raw.saturating_sub(8))
    })
}

impl TabletEvent {
    /// A libinput tool event's identity and axes, its position still raw.
    fn from_tool<E: TabletToolEvent<LibinputInputBackend>>(event: &E, phase: TabletPhase) -> Self {
        let device = event.device();
        Self {
            tablet: smithay::wayland::tablet_manager::TabletDescriptor {
                name: device.name().to_string(),
                usb_id: smithay::backend::input::Device::usb_id(&device),
                syspath: smithay::backend::input::Device::syspath(&device),
            },
            tool: event.tool(),
            phase,
            x: 0.0,
            y: 0.0,
            pressure: event.pressure(),
            distance: event.distance(),
            tilt: event.tilt(),
            rotation: event.rotation(),
            slider: event.slider_position(),
            wheel: (event.wheel_delta(), event.wheel_delta_discrete()),
            as_pointer: false,
            tip_button: Some(crate::input::BTN_LEFT),
        }
    }
}

/// libinput half of [`ConfigurableDevice`]. Every failure is ignored: libinput errors on an
/// unsupported setting, and [`input_config::plan_for`]'s capability checks already avoid asking;
/// anything left is a driver quirk that must not take the session down.
impl ConfigurableDevice for Device {
    fn caps(&self) -> DeviceCaps {
        device_caps(self)
    }

    fn apply(&mut self, plan: &DevicePlan) {
        if let Some(on) = plan.tap {
            let _ = self.config_tap_set_enabled(on);
        }
        if let Some(on) = plan.tap_drag {
            let _ = self.config_tap_set_drag_enabled(on);
        }
        if let Some(on) = plan.tap_drag_lock {
            let _ = self.config_tap_set_drag_lock_enabled(on);
        }
        if let Some(on) = plan.natural_scroll {
            let _ = self.config_scroll_set_natural_scroll_enabled(on);
        }
        if let Some(on) = plan.disable_while_typing {
            let _ = self.config_dwt_set_enabled(on);
        }
        if let Some(on) = plan.middle_emulation {
            let _ = self.config_middle_emulation_set_enabled(on);
        }
        if let Some(speed) = plan.accel_speed() {
            let _ = self.config_accel_set_speed(speed);
        }
        if let Some(on) = plan.left_handed {
            let _ = self.config_left_handed_set(on);
        }
        if let Some(mode) = plan.send_events {
            let _ = self.config_send_events_set_mode(match mode {
                SendEvents::Enabled => SendEventsMode::ENABLED,
                SendEvents::Disabled => SendEventsMode::DISABLED,
                SendEvents::DisabledOnExternalMouse => SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE,
            });
        }
        if let Some(flat) = plan.flat_acceleration {
            let _ = self.config_accel_set_profile(if flat {
                AccelProfile::Flat
            } else {
                AccelProfile::Adaptive
            });
        }
        if let Some(method) = plan.click_method {
            let _ = self.config_click_set_method(match method {
                ClickMethod::ButtonAreas => LibinputClickMethod::ButtonAreas,
                ClickMethod::Clickfinger => LibinputClickMethod::Clickfinger,
            });
        }
        if let Some(method) = plan.scroll_method {
            let _ = self.config_scroll_set_method(match method {
                ScrollMethod::TwoFinger => LibinputScrollMethod::TwoFinger,
                ScrollMethod::Edge => LibinputScrollMethod::Edge,
            });
        }
    }
}

/// Ask one libinput device what it can be configured to do.
fn device_caps(device: &Device) -> DeviceCaps {
    let click_methods = device.config_click_methods();
    let scroll_methods = device.config_scroll_methods();
    DeviceCaps {
        supports_tap: device.config_tap_finger_count() > 0,
        supports_natural_scroll: device.config_scroll_has_natural_scroll(),
        supports_accel: device.config_accel_is_available(),
        supports_dwt: device.config_dwt_is_available(),
        supports_middle_emulation: device.config_middle_emulation_is_available(),
        is_pointer: device.has_capability(DeviceCapability::Pointer),
        supports_left_handed: device.config_left_handed_is_available(),
        supports_flat_acceleration: device.config_accel_profiles().contains(&AccelProfile::Flat),
        supports_click_areas: click_methods.contains(&LibinputClickMethod::ButtonAreas),
        supports_clickfinger: click_methods.contains(&LibinputClickMethod::Clickfinger),
        default_click_method: match device.config_click_default_method() {
            Some(LibinputClickMethod::ButtonAreas) => Some(ClickMethod::ButtonAreas),
            Some(LibinputClickMethod::Clickfinger) => Some(ClickMethod::Clickfinger),
            _ => None,
        },
        supports_two_finger_scroll: scroll_methods.contains(&LibinputScrollMethod::TwoFinger),
        supports_edge_scroll: scroll_methods.contains(&LibinputScrollMethod::Edge),
        supports_disable_on_external_mouse: device
            .config_send_events_modes()
            .contains(SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE),
        // Key 30 is A: a device with letters, not a power button.
        is_keyboard: device.has_capability(DeviceCapability::Keyboard)
            && device.keyboard_has_key(30).unwrap_or(false),
        is_touch: device.has_capability(DeviceCapability::Touch),
        is_tablet_tool: device.has_capability(DeviceCapability::TabletTool),
        is_tablet_pad: device.has_capability(DeviceCapability::TabletPad),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "in a test these are the assertion")]

    use super::*;

    /// The button a pad's settings pick for its map holds the map up instead of reaching an app;
    /// every other control is itself.
    #[test]
    fn the_map_button_holds_the_map_and_reaches_no_app() {
        let press = |button, pressed| PadAction::Button { button, pressed };
        assert_eq!(
            map_button_action(press(2, true), Some(2)),
            PadAction::ShowMap {
                button: 2,
                held: true
            }
        );
        assert_eq!(
            map_button_action(press(2, false), Some(2)),
            PadAction::ShowMap {
                button: 2,
                held: false
            }
        );
        assert_eq!(map_button_action(press(1, true), Some(2)), press(1, true));
        assert_eq!(map_button_action(press(2, true), None), press(2, true));
        let ring = PadAction::Ring {
            ring: 0,
            degrees: Some(10.0),
        };
        assert_eq!(map_button_action(ring, Some(0)), ring);
    }

    /// What a pad with two mode groups offers a pane: each ring and strip in its group's modes,
    /// and the buttons that switch them, which no group holds.
    #[test]
    fn a_pads_controls_are_offered_in_the_modes_their_groups_switch_between() {
        let controls = PadControls {
            buttons: 5,
            rings: 2,
            strips: 1,
            groups: vec![
                TabletPadGroupDescriptor {
                    buttons: vec![0, 1],
                    rings: vec![0],
                    strips: vec![0],
                    modes: 3,
                },
                TabletPadGroupDescriptor {
                    buttons: vec![2],
                    rings: vec![1],
                    strips: Vec::new(),
                    modes: 1,
                },
            ],
            modes: vec![0, 0],
        };
        let offered = offering(&controls);
        assert_eq!(offered.buttons, 5);
        assert_eq!(
            offered.rings,
            vec![3, 1],
            "a ring keeps its own group's mode count"
        );
        assert_eq!(offered.strips, vec![3]);
        assert_eq!(
            offered.mode_buttons,
            vec![3, 4],
            "buttons in no group switch the pad's modes"
        );
    }
}
