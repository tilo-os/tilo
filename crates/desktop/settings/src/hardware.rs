//! Typed, validated compositor-facing hardware preferences.
//!
//! Settings never invents capabilities: callers pass a live [`OutputDescriptor`] to
//! [`DisplayConfig::validate_for`] and only the resulting plan may be applied. These files are
//! durable intent; DRM and libinput remain the authority for what the attached hardware can do.

use std::collections::{BTreeMap, BTreeSet};

use crate::keyboard_shortcuts::{ShortcutCategory, ShortcutHome};

use serde::{Deserialize, Serialize};
use tilo_clock::unix_now_ms;
use tilo_lock::MutexRecover as _;

mod profiles;

pub use profiles::{
    AttachedOutput, DisplayProfile, DisplayProfiles, DisplaySet, MonitorHistory, MonitorLast,
    same_scale,
};

#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum OutputTransform {
    #[default]
    Normal,
    Rotate90,
    Rotate180,
    Rotate270,
}

crate::read_through_json_value!(OutputTransform);

pub fn logical_extent(mode: (u32, u32), scale: f64, transform: OutputTransform) -> (u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded and clamped to [0, u32::MAX] first"
    )]
    let axis = |px: u32| {
        (f64::from(px) / scale)
            .round()
            .clamp(0.0, f64::from(u32::MAX)) as u32
    };
    let (w, h) = (axis(mode.0), axis(mode.1));
    if matches!(
        transform,
        OutputTransform::Rotate90 | OutputTransform::Rotate270
    ) {
        (h, w)
    } else {
        (w, h)
    }
}

/// The refresh rate a mode of a requested size is picked by first: the one nearest to it, as vkms
/// offers sixty hertz and its neighbours.
const PREFERRED_REFRESH_MHZ: u32 = 60_000;

/// The layout `specs` (a width, height and scale each, left to right) make on `outputs`: the nth
/// connector, in connector order as vkms numbers them, gets the nth spec; they sit left to right,
/// top-aligned, edge to edge in logical pixels, the first one primary.
///
/// # Errors
/// A different number of outputs and specs, a monitor offering no mode of a spec's size, or a
/// layout the display settings refuse.
pub fn plan_layout(
    outputs: &[DisplayOutputSnapshot],
    specs: &[(u32, u32, f64)],
) -> Result<DisplayConfig, String> {
    if outputs.len() != specs.len() {
        return Err(format!(
            "the compositor shows {} output(s), and {} are asked for ({})",
            outputs.len(),
            specs.len(),
            specs
                .iter()
                .map(|(width, height, scale)| format!("{width}x{height}@{scale}"))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    let mut ordered: Vec<&DisplayOutputSnapshot> = outputs.iter().collect();
    ordered.sort_by_key(|output| connector_order(output.descriptor.label()));
    let mut config = DisplayConfig::default();
    let mut x: i32 = 0;
    for (index, (output, spec)) in ordered.iter().zip(specs).enumerate() {
        let (width, height, scale) = *spec;
        let mode = pick_mode(&output.descriptor.modes, width, height).ok_or_else(|| {
            format!(
                "{} offers no {width}x{height} mode; it has {}",
                output.descriptor.label(),
                sizes(&output.descriptor.modes)
            )
        })?;
        config.outputs.insert(
            output.descriptor.connector.clone(),
            OutputConfig {
                enabled: true,
                primary: index == 0,
                x,
                y: 0,
                scale,
                transform: OutputTransform::Normal,
                mode: Some(mode),
                ..OutputConfig::default()
            },
        );
        let (width, _) = logical_extent((mode.width, mode.height), scale, OutputTransform::Normal);
        x = x.saturating_add(i32::try_from(width).unwrap_or(i32::MAX));
    }
    let descriptors: Vec<_> = outputs.iter().map(|o| o.descriptor.clone()).collect();
    config
        .validate_for(&descriptors)
        .map_err(|error| format!("the display settings refuse this layout: {error:?}"))?;
    Ok(config)
}

/// `Virtual-2` sorts before `Virtual-10`.
fn connector_order(label: &str) -> (String, u64) {
    let name = label.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = label.strip_prefix(name).unwrap_or_default();
    (name.to_owned(), number.parse().unwrap_or(0))
}

fn pick_mode(modes: &[OutputMode], width: u32, height: u32) -> Option<OutputMode> {
    modes
        .iter()
        .filter(|mode| mode.width == width && mode.height == height)
        .min_by_key(|mode| mode.refresh_mhz.abs_diff(PREFERRED_REFRESH_MHZ))
        .copied()
}

fn sizes(modes: &[OutputMode]) -> String {
    let mut sizes: Vec<(u32, u32)> = modes.iter().map(|mode| (mode.width, mode.height)).collect();
    sizes.sort_unstable();
    sizes.dedup();
    if sizes.is_empty() {
        return "no modes".into();
    }
    sizes
        .iter()
        .rev()
        .map(|(width, height)| format!("{width}x{height}"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct OutputMode {
    pub width: u32,
    pub height: u32,
    /// Milli-Hz keeps 59.94 and 60 Hz distinct.
    pub refresh_mhz: u32,
}

crate::read_through_json_value!(OutputMode);

impl OutputMode {
    /// How a person reads the mode: `1920 × 1080 at 60 Hz`, with the rate's
    /// fraction only when it has one (`59.94 Hz`).
    pub fn label(self) -> String {
        let hz = format!("{:.2}", f64::from(self.refresh_mhz) / 1000.0);
        let hz = hz.trim_end_matches('0').trim_end_matches('.');
        format!("{} × {} at {hz} Hz", self.width, self.height)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", default)]
pub struct MonitorIdentity {
    pub make: String,
    /// The monitor-name descriptor, else the product code, e.g.
    /// `DELL U2720Q` or `0x40a4`.
    pub model: String,
    pub serial: String,
    pub physical_size_mm: Option<(u32, u32)>,
}

crate::read_through_json_value!(MonitorIdentity);

impl MonitorIdentity {
    /// The name a person recognises, e.g. `Dell U2720Q`. Monitor-name
    /// descriptors usually already start with the brand, so it is not
    /// repeated.
    pub fn display_name(&self) -> String {
        let make = self.make.trim();
        let model = self.model.trim();
        let model_names_make = model
            .split_whitespace()
            .next()
            .is_some_and(|first| first.eq_ignore_ascii_case(make));
        match (make.is_empty(), model.is_empty()) {
            (_, true) => make.to_owned(),
            (true, false) => model.to_owned(),
            (false, false) if model_names_make => {
                let rest = model.get(make.len()..).unwrap_or_default();
                format!("{make}{rest}")
            }
            (false, false) => format!("{make} {model}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct OutputDescriptor {
    /// Collision-free output key used by persisted display intent. This is
    /// the familiar DRM connector label when it is unique, and a
    /// card-qualified key only when another card exposes the same label.
    pub connector: String,
    /// Raw connector label exposed by DRM, e.g. `eDP-1` or `HDMI-A-1`.
    pub connector_label: String,
    pub modes: Vec<OutputMode>,
    pub hdr: bool,
    pub vrr: bool,
    pub color_profiles: Vec<String>,
    pub monitor: Option<MonitorIdentity>,
}

crate::read_through_json_value!(OutputDescriptor);

impl OutputDescriptor {
    pub fn label(&self) -> &str {
        if self.connector_label.is_empty() {
            &self.connector
        } else {
            &self.connector_label
        }
    }

    pub fn card_qualifier(&self) -> Option<&str> {
        self.connector
            .strip_suffix(self.label())
            .and_then(|prefix| prefix.strip_suffix('/'))
    }
}

/// One compositor-published output capability snapshot.  Settings consumes
/// this instead of probing DRM itself: the process that owns KMS is the only
/// authority that can say which modes and output features are actually
/// usable by the active renderer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct DisplayOutputSnapshot {
    pub descriptor: OutputDescriptor,
    pub current_mode: OutputMode,
    /// The scale the compositor shows this output at: its live scale while
    /// it is on, else the one it would choose for it unconfigured. An output
    /// with no saved entry runs at the compositor's own choice, so this is
    /// the scale a layout must keep when it first writes one.
    pub scale: f64,
    pub builtin: bool,
    /// The sink/EDID may support HDR even when the active scanout pipeline
    /// cannot safely signal or encode it. `descriptor.hdr` is the usable
    /// capability; this field explains the distinction without creating a
    /// decorative toggle.
    pub sink_hdr: bool,
    pub hdr_unavailable_reason: Option<HdrUnavailable>,
    pub sink_vrr: bool,
    pub vrr_unavailable_reason: Option<AdaptiveSyncUnavailable>,
    /// Why this connected display is dark: the compositor tried to light it
    /// and could not. `None` for a display that is lit, or off by choice.
    #[serde(default)]
    pub unavailable_reason: Option<OutputUnavailable>,
    /// Stable profile identifier (currently the canonical ICC path) to a
    /// user-facing label. Only profiles in this map may be selected.
    pub color_profile_labels: BTreeMap<String, String>,
}

crate::read_through_json_value!(DisplayOutputSnapshot);

impl DisplayOutputSnapshot {
    pub fn unconfigured(&self) -> OutputConfig {
        OutputConfig::at_scale(self.scale)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum OutputUnavailable {
    /// The output was switched on but no frame reached the display: the
    /// link to it did not come up (a `DisplayPort` link that failed training,
    /// a cable or adapter fault). Reconnecting the display tries again.
    LinkDown,
    DriverRejected,
}

crate::read_through_json_value!(OutputUnavailable);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum HdrUnavailable {
    /// The kernel driver lacks a connector property HDR signalling needs:
    /// `HDR_OUTPUT_METADATA`, a `BT2020_RGB` `Colorspace`, or a `max bpc`
    /// of at least 10.
    DriverUnsupported,
    /// No 10-bit or half-float scanout buffer could be created or shown.
    FormatUnsupported,
    DriverRejected,
}

crate::read_through_json_value!(HdrUnavailable);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum AdaptiveSyncUnavailable {
    DriverUnsupported,
    /// The driver refused to enable adaptive sync when it was requested.
    DriverRejected,
}

crate::read_through_json_value!(AdaptiveSyncUnavailable);

/// Read-only state written atomically by the compositor in the private user
/// runtime directory. It is deliberately separate from durable intent:
/// unplugging a monitor changes this document, not the user's saved layout.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", default)]
pub struct DisplayHardwareSnapshot {
    pub generated_unix_ms: u64,
    pub backend: String,
    pub publisher_pid: u32,
    /// Linux `/proc/<pid>/stat` start-time ticks. With the PID it names the
    /// publisher's lease (see [`publisher_identity`]), so a stale runtime file
    /// cannot become trusted after PID reuse.
    pub publisher_start_ticks: u64,
    pub outputs: Vec<DisplayOutputSnapshot>,
    pub layout: Vec<LiveOutputPlacement>,
}

crate::read_through_json_value!(DisplayHardwareSnapshot);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct LiveOutputPlacement {
    pub connector: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

crate::read_through_json_value!(LiveOutputPlacement);

static PUBLISHED_DISPLAYS: crate::published::Published<DisplayHardwareSnapshot> =
    crate::published::Published::new();

impl DisplayHardwareSnapshot {
    /// The live publisher's snapshot, read from its runtime file. The
    /// publishing process itself reads [`Self::published`] instead.
    pub fn load() -> Option<Self> {
        let path = display_snapshot_path()?;
        let snapshot: Self = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
        publisher_live_in(
            path.parent()?,
            snapshot.publisher_pid,
            snapshot.publisher_start_ticks,
        )
        .then_some(snapshot)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = display_snapshot_path()
            .ok_or_else(|| std::io::Error::other("XDG_RUNTIME_DIR is unavailable"))?;
        PUBLISHED_DISPLAYS.set(&path, self.clone());
        let mut body = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        body.push(b'\n');
        tilo_files::native::atomic::write_creating_parent(&path, &body)
    }

    /// The snapshot this process last [`saved`](Self::save), from memory:
    /// the compositor's own readers take its displays from here, never from
    /// the file it wrote for Settings.
    pub fn published() -> Option<std::sync::Arc<Self>> {
        PUBLISHED_DISPLAYS.get(&display_snapshot_path()?)
    }

    pub fn published_generation() -> u64 {
        PUBLISHED_DISPLAYS.generation()
    }
}

pub fn publisher_identity() -> std::io::Result<(u32, u64)> {
    let path = display_snapshot_path()
        .ok_or_else(|| std::io::Error::other("XDG_RUNTIME_DIR is unavailable"))?;
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("display snapshot path has no parent"))?;
    publisher_identity_in(dir)
}

pub fn publisher_identity_in(dir: &std::path::Path) -> std::io::Result<(u32, u64)> {
    static LEASES: std::sync::Mutex<Vec<(std::path::PathBuf, advisory_lock::FileLock)>> =
        std::sync::Mutex::new(Vec::new());
    let pid = std::process::id();
    let start_ticks = process_start_ticks(pid)
        .ok_or_else(|| std::io::Error::other("this process has no readable start time"))?;
    let path = publisher_lease_path(dir, pid, start_ticks);
    let mut leases = LEASES.lock_recover();
    if !leases.iter().any(|(held, _)| *held == path) {
        tilo_files::native::create_dir_all(dir)?;
        let lease = advisory_lock::FileLock::try_open(&path, advisory_lock::LockMode::Exclusive)
            .map_err(|error| match error {
                advisory_lock::TryLockError::WouldBlock => {
                    std::io::Error::other("another open file already holds this publisher's lease")
                }
                advisory_lock::TryLockError::Error(error) => error,
            })?;
        leases.push((path, lease));
    }
    drop(leases);
    Ok((pid, start_ticks))
}

pub fn publisher_live_in(dir: &std::path::Path, pid: u32, start_ticks: u64) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(lease) = std::fs::File::open(publisher_lease_path(dir, pid, start_ticks)) else {
        return false;
    };
    matches!(
        advisory_lock::FileLock::try_shared(lease),
        Err(advisory_lock::TryLockError::WouldBlock)
    )
}

fn publisher_lease_path(dir: &std::path::Path, pid: u32, start_ticks: u64) -> std::path::PathBuf {
    dir.join(format!("publisher-{pid}-{start_ticks}.lock"))
}

pub fn process_start_ticks(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name is parenthesised and may contain spaces or `)`, so
    // split only after its final closing paren. starttime is field 22, which
    // is index 19 in the remainder beginning at field 3.
    let (_, remainder) = stat.rsplit_once(") ")?;
    remainder.split_whitespace().nth(19)?.parse().ok()
}

/// The compositor/Settings handshake for a potentially screen-blanking
/// change. Settings writes `Requested`; the compositor validates and applies
/// it, then changes it to `AwaitingConfirmation`. Only `ConfirmRequested`
/// commits durable intent. A timeout or `RevertRequested` restores
/// `previous`, including after Settings itself crashed.
#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum DisplayTransactionState {
    #[default]
    Requested,
    AwaitingConfirmation,
    ConfirmRequested,
    RevertRequested,
    Confirmed,
    Reverted,
    Rejected,
}

crate::read_through_json_value!(DisplayTransactionState);

#[cfg(feature = "model")]
tilo_resource::json_model!(DisplayTransactionState);

pub const DISPLAY_TRANSACTION_SECTION: &str = "display_transaction";

#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", default)]
pub struct DisplayTransaction {
    pub id: u64,
    pub state: DisplayTransactionState,
    /// The monitors the candidate was arranged for. It applies only while
    /// exactly this set is attached, and is remembered as its layout.
    pub set: DisplaySet,
    pub previous: DisplayConfig,
    pub candidate: DisplayConfig,
    pub deadline_unix_ms: Option<u64>,
    pub message: Option<String>,
}

crate::read_through_json_value!(DisplayTransaction);

#[cfg(feature = "model")]
tilo_resource::json_model!(DisplayTransaction);

impl Default for DisplayTransaction {
    fn default() -> Self {
        Self {
            id: 0,
            state: DisplayTransactionState::Requested,
            set: DisplaySet::default(),
            previous: DisplayConfig::default(),
            candidate: DisplayConfig::default(),
            deadline_unix_ms: None,
            message: None,
        }
    }
}

impl DisplayTransaction {
    pub const CONFIRM_TIMEOUT_MS: u64 = 15_000;

    pub fn request(set: DisplaySet, candidate: DisplayConfig) -> std::io::Result<Self> {
        let transaction = Self::prepare_request(set, candidate)?;
        if super::installed_source().is_some() {
            transaction.save()?;
            return Ok(transaction);
        }
        // A process outside the session asks it for the change by the section's verb: one
        // step, which the compositor reads whole.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let change = serde_json::to_value(&transaction).map_err(std::io::Error::other)?;
            super::outside::run_on_this_device(DISPLAY_TRANSACTION_SECTION, "request", change)?;
            Ok(transaction)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err(super::no_settings())
        }
    }

    pub fn prepare_request(set: DisplaySet, candidate: DisplayConfig) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static LAST_REQUEST: AtomicU64 = AtomicU64::new(0);
        let now = unix_now_ms();
        let previous = LAST_REQUEST
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |previous| {
                previous.checked_add(1).map(|next| next.max(now))
            })
            .map_err(|_| std::io::Error::other("display request identities exhausted"))?;
        Ok(Self {
            id: previous.saturating_add(1).max(now),
            state: DisplayTransactionState::Requested,
            previous: DisplayConfig::load_for(&set),
            set,
            candidate,
            deadline_unix_ms: None,
            message: None,
        })
    }

    pub fn load() -> Option<Self> {
        Self::from_section(super::load_section("display_transaction"))
    }

    fn from_section(section: serde_json::Map<String, serde_json::Value>) -> Option<Self> {
        if !section.contains_key("id") {
            return None;
        }
        let value = serde_json::Value::Object(section);
        serde_json::from_value(value).ok()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let value = serde_json::to_value(self).map_err(std::io::Error::other)?;
        super::update_section(
            "display_transaction",
            value.as_object().cloned().unwrap_or_default(),
        )
    }

    pub fn request_confirmation(&mut self) -> std::io::Result<()> {
        if self.state == DisplayTransactionState::AwaitingConfirmation {
            self.state = DisplayTransactionState::ConfirmRequested;
            self.save()?;
        }
        Ok(())
    }

    pub fn request_revert(&mut self) -> std::io::Result<()> {
        if matches!(
            self.state,
            DisplayTransactionState::Requested
                | DisplayTransactionState::AwaitingConfirmation
                | DisplayTransactionState::ConfirmRequested
        ) {
            self.state = DisplayTransactionState::RevertRequested;
            self.save()?;
        }
        Ok(())
    }

    pub fn expired(&self, now_unix_ms: u64) -> bool {
        self.state == DisplayTransactionState::AwaitingConfirmation
            && self.deadline_unix_ms.is_some_and(|d| now_unix_ms >= d)
    }
}

/// Private session state path. A relative or absent `XDG_RUNTIME_DIR` is not
/// accepted: falling back to `/tmp` would let another user forge display
/// capabilities shown by Settings.
pub fn display_snapshot_path() -> Option<std::path::PathBuf> {
    tilo_paths::xdg::runtime_dir().map(|path| path.join("tilo/display-state.json"))
}

/// What kind of input device libinput reports, as far as Settings cares:
/// each kind has its own section, shown only while one is attached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputDeviceKind {
    Touchpad,
    Mouse,
    Keyboard,
    Touchscreen,
    Tablet,
    TabletPad,
    #[default]
    #[serde(other)]
    Other,
}

/// The identity input preferences are keyed by: USB vendor and product id
/// plus the kernel's device name, so two identical tablets share settings
/// while a tablet's pen and pad (same ids, different names) do not.
pub fn input_device_key(vendor: u32, product: u32, name: &str) -> String {
    format!("{vendor:04x}:{product:04x}:{}", name.trim())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputDeviceSnapshot {
    pub key: String,
    pub name: String,
    pub kind: InputDeviceKind,
    pub pad_buttons: u32,
    /// A tablet pad's touch rings, in libinput's order: how many modes each
    /// one's mode group has.
    pub pad_rings: Vec<u32>,
    pub pad_strips: Vec<u32>,
    pub pad_mode_buttons: Vec<u32>,
    /// The physical device this one is part of, as libinput groups them:
    /// a drawing tablet's pen and its pad share it, so they are one device
    /// to the person. Empty when the publisher didn't say.
    pub physical_device: String,
}

/// Read-only state written atomically by the compositor in the private user
/// runtime directory: the input devices attached right now. Like
/// [`DisplayHardwareSnapshot`] it is separate from durable intent, so
/// unplugging a device hides its section without forgetting its settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputHardwareSnapshot {
    pub publisher_pid: u32,
    pub publisher_start_ticks: u64,
    pub devices: Vec<InputDeviceSnapshot>,
    /// Last typing keyboard; presentation state, never a saved assignment.
    pub active_keyboard: Option<String>,
}

impl InputHardwareSnapshot {
    pub fn load() -> Option<Self> {
        Self::load_at(&input_snapshot_path()?)
    }

    pub fn load_at(path: &std::path::Path) -> Option<Self> {
        let snapshot: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        publisher_live_in(
            path.parent()?,
            snapshot.publisher_pid,
            snapshot.publisher_start_ticks,
        )
        .then_some(snapshot)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = input_snapshot_path()
            .ok_or_else(|| std::io::Error::other("XDG_RUNTIME_DIR is unavailable"))?;
        self.save_at(&path)
    }

    pub fn save_at(&self, path: &std::path::Path) -> std::io::Result<()> {
        let mut body = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        body.push(b'\n');
        tilo_files::native::atomic::write_creating_parent(path, &body)
    }

    pub fn has(&self, kind: InputDeviceKind) -> bool {
        self.devices.iter().any(|device| device.kind == kind)
    }

    pub fn of_kind(&self, kind: InputDeviceKind) -> Vec<&InputDeviceSnapshot> {
        let mut seen = BTreeSet::new();
        self.devices
            .iter()
            .filter(|device| device.kind == kind && seen.insert(device.key.as_str()))
            .collect()
    }
}

/// Private session state path for [`InputHardwareSnapshot`]; like
/// [`display_snapshot_path`] it never falls back to a shared directory.
pub fn input_snapshot_path() -> Option<std::path::PathBuf> {
    tilo_paths::xdg::runtime_dir().map(|path| path.join("tilo/input-state.json"))
}

pub const TABLETS_KEY: &str = "tablets";

/// What a pen barrel button does. `Default` reports the button as itself:
/// tablet-aware apps see a pen button, everything else a right (lower
/// button) or middle (upper button) click.
#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum StylusButtonAction {
    #[default]
    Default,
    Left,
    Middle,
    Right,
    Back,
    Forward,
    /// Press the chord bound to this desktop shortcut.
    Shortcut(ShortcutAction),
    Disabled,
}

crate::read_through_json_value!(StylusButtonAction);

/// What the eraser end of a pen does. `Native` reports it as an eraser:
/// tablet-aware apps erase with it, everything else sees a left click.
#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum EraserAction {
    #[default]
    Native,
    /// Touching the surface presses this mouse button in every app.
    Left,
    Middle,
    Right,
    Back,
    Forward,
    /// Touching the surface presses the chord bound to this shortcut.
    Shortcut(ShortcutAction),
}

crate::read_through_json_value!(EraserAction);

/// What turning a pad's touch ring or sliding along its strip does in an app
/// that does not take tablet input itself. Tablet-aware apps always get the
/// ring and strip as they are.
#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum PadDialAction {
    Nothing,
    /// Scroll whatever is under the pointer.
    #[default]
    Scroll,
    /// Zoom in and out (Ctrl+= and Ctrl+-).
    Zoom,
    /// Grow and shrink the brush (`]` and `[`), as drawing apps bind them.
    BrushSize,
    /// Step the output volume.
    Volume,
    /// Step the display brightness.
    Brightness,
}

crate::read_through_json_value!(PadDialAction);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PadDial {
    Ring(u32),
    Strip(u32),
}

/// Pressure curves Settings offers, softest first, as Bézier control points
/// `[x1, y1, x2, y2]` between `(0, 0)` and `(1, 1)`. The middle one is linear.
pub const PRESSURE_CURVE_PRESETS: [[f64; 4]; 7] = [
    [0.0, 0.75, 0.25, 1.0],
    [0.0, 0.5, 0.5, 1.0],
    [0.0, 0.25, 0.75, 1.0],
    [0.0, 0.0, 1.0, 1.0],
    [0.25, 0.0, 1.0, 0.75],
    [0.5, 0.0, 1.0, 0.5],
    [0.75, 0.0, 1.0, 0.25],
];

/// The preset for a soft (`0.0`) … firm (`1.0`) slider position.
pub fn pressure_curve_for_feel(feel: f64) -> [f64; 4] {
    let feel = if feel.is_finite() {
        feel.clamp(0.0, 1.0)
    } else {
        0.5
    };
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "feel is clamped to [0, 1], so the index is within 0..=6"
    )]
    let index = (feel * 6.0).round() as usize;
    PRESSURE_CURVE_PRESETS
        .get(index)
        .copied()
        .unwrap_or(PRESSURE_CURVE_PRESETS[3])
}

pub fn feel_for_pressure_curve(curve: [f64; 4]) -> f64 {
    let distance = |preset: &[f64; 4]| -> f64 {
        preset
            .iter()
            .zip(curve.iter())
            .map(|(a, b)| (a - b).powi(2))
            .sum()
    };
    let nearest = PRESSURE_CURVE_PRESETS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
        .map_or(3, |(index, _)| index);
    #[allow(clippy::cast_precision_loss, reason = "index is at most 6")]
    let position = nearest as f64 / 6.0;
    position
}

/// One drawing tablet's settings, stored per device identity so each
/// tablet keeps its own mapping when several are used.
#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", default)]
pub struct TabletConfig {
    /// Collision-free output key ([`OutputDescriptor::connector`]) the
    /// tablet maps onto; `None` spans the whole desktop.
    pub output: Option<String>,
    /// Use only the part of the tablet that has the target's shape, so
    /// strokes are not stretched.
    pub keep_aspect: bool,
    /// Turn the tablet half a turn, for use with its buttons on the right.
    pub left_handed: bool,
    /// Bézier control points `[x1, y1, x2, y2]`; see
    /// [`PRESSURE_CURVE_PRESETS`].
    pub pressure_curve: [f64; 4],
    /// The barrel button nearest the tip.
    pub lower_button: StylusButtonAction,
    /// The barrel button further from the tip.
    pub upper_button: StylusButtonAction,
    /// A third barrel button, on pens that have one.
    pub third_button: StylusButtonAction,
    /// What the eraser end of the pen does.
    pub eraser: EraserAction,
    /// Pad button number (libinput's, from zero) to the shortcut it runs.
    pub pad_buttons: BTreeMap<u32, ShortcutAction>,
    /// The pad button that shows what every control does while held, as
    /// the mode buttons do. It runs no shortcut of its own.
    pub pad_map_button: Option<u32>,
    /// Pad ring number to what it does in each mode of its mode group,
    /// indexed by mode. Modes past the end scroll.
    pub pad_rings: BTreeMap<u32, Vec<PadDialAction>>,
    /// Pad strip number to what it does in each mode, like
    /// [`Self::pad_rings`].
    pub pad_strips: BTreeMap<u32, Vec<PadDialAction>>,
}

crate::read_through_json_value!(TabletConfig);

#[cfg(feature = "model")]
tilo_resource::json_model!(TabletConfig => named);

impl TabletConfig {
    fn dials(&self, dial: PadDial) -> (&BTreeMap<u32, Vec<PadDialAction>>, u32) {
        match dial {
            PadDial::Ring(index) => (&self.pad_rings, index),
            PadDial::Strip(index) => (&self.pad_strips, index),
        }
    }

    pub fn dial_action(&self, dial: PadDial, mode: u32) -> PadDialAction {
        let (dials, index) = self.dials(dial);
        dials
            .get(&index)
            .and_then(|modes| modes.get(usize::try_from(mode).ok()?))
            .copied()
            .unwrap_or_default()
    }

    pub fn set_dial_action(&mut self, dial: PadDial, mode: u32, action: PadDialAction) {
        let (dials, index) = match dial {
            PadDial::Ring(index) => (&mut self.pad_rings, index),
            PadDial::Strip(index) => (&mut self.pad_strips, index),
        };
        let Ok(mode) = usize::try_from(mode) else {
            return;
        };
        let modes = dials.entry(index).or_default();
        if modes.len() <= mode {
            modes.resize(mode.saturating_add(1), PadDialAction::default());
        }
        if let Some(slot) = modes.get_mut(mode) {
            *slot = action;
        }
        while modes.last() == Some(&PadDialAction::default()) {
            modes.pop();
        }
        if modes.is_empty() {
            dials.remove(&index);
        }
    }
}

impl Default for TabletConfig {
    fn default() -> Self {
        Self {
            output: None,
            keep_aspect: false,
            left_handed: false,
            pressure_curve: PRESSURE_CURVE_PRESETS[3],
            lower_button: StylusButtonAction::Default,
            upper_button: StylusButtonAction::Default,
            third_button: StylusButtonAction::Default,
            eraser: EraserAction::Native,
            pad_buttons: BTreeMap::new(),
            pad_map_button: None,
            pad_rings: BTreeMap::new(),
            pad_strips: BTreeMap::new(),
        }
    }
}

pub fn tablets_from_section(
    section: &serde_json::Map<String, serde_json::Value>,
) -> BTreeMap<String, TabletConfig> {
    section
        .get(TABLETS_KEY)
        .map(tablets_from_value)
        .unwrap_or_default()
}

fn tablets_from_value(value: &serde_json::Value) -> BTreeMap<String, TabletConfig> {
    value
        .as_object()
        .map(|tablets| {
            tablets
                .iter()
                .filter_map(|(key, value)| {
                    serde_json::from_value(value.clone())
                        .ok()
                        .map(|config| (key.clone(), config))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn lenient_tablets<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, TabletConfig>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(tablets_from_value(&value))
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "four independent per-output toggles serialised by field name; consumers in \
              other crates read and persist them directly"
)]
#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", default)]
pub struct OutputConfig {
    pub enabled: bool,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: OutputTransform,
    pub mode: Option<OutputMode>,
    pub mirror_of: Option<String>,
    pub hdr: bool,
    /// How bright ordinary (SDR) content is while this output runs in HDR,
    /// in cd/m². 203 is the ITU BT.2408 reference white.
    pub sdr_brightness_nits: u16,
    /// Adaptive sync is allowed on this output. The compositor engages it
    /// only while a fullscreen window is shown there (games, video) and
    /// keeps the fixed refresh rate for the desktop, where uneven frame
    /// times make many panels flicker. Inert on a sink that cannot do it.
    pub vrr: bool,
    pub color_profile: Option<String>,
}

crate::read_through_json_value!(OutputConfig);

impl OutputConfig {
    pub fn at_scale(scale: f64) -> Self {
        Self {
            scale: if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            },
            ..Self::default()
        }
    }
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            primary: false,
            x: 0,
            y: 0,
            scale: 1.0,
            transform: OutputTransform::Normal,
            mode: None,
            mirror_of: None,
            hdr: false,
            sdr_brightness_nits: DEFAULT_SDR_BRIGHTNESS_NITS,
            vrr: true,
            color_profile: None,
        }
    }
}

/// SDR content brightness on an HDR output unless the user picks another:
/// the ITU BT.2408 reference white, where HDR video expects SDR white.
pub const DEFAULT_SDR_BRIGHTNESS_NITS: u16 = 203;
pub const SDR_BRIGHTNESS_NITS_RANGE: std::ops::RangeInclusive<u16> = 80..=480;

#[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", default)]
pub struct DisplayConfig {
    pub outputs: BTreeMap<String, OutputConfig>,
}

crate::read_through_json_value!(DisplayConfig);

#[cfg(feature = "model")]
tilo_resource::json_model!(DisplayConfig);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayConfigError {
    NoEnabledOutput,
    MultiplePrimary,
    UnknownMirrorTarget { output: String, target: String },
    MirrorCycle { output: String },
    IncompatibleMirrorModes { output: String, target: String },
    UnsupportedMode { output: String },
    InvalidScale { output: String },
    UnsupportedHdr { output: String },
    UnsupportedColorProfile { output: String },
}

impl DisplayConfig {
    #[must_use]
    pub fn needs_confirmation_from(&self, previous: &DisplayConfig) -> bool {
        self.outputs.iter().any(|(connector, next)| {
            let Some(before) = previous.outputs.get(connector) else {
                return true;
            };
            next.enabled != before.enabled
                || (next.enabled
                    && (next.mode != before.mode
                        || next.mirror_of != before.mirror_of
                        || next.hdr != before.hdr
                        || next.vrr != before.vrr))
        }) || previous
            .outputs
            .keys()
            .any(|connector| !self.outputs.contains_key(connector))
    }

    pub fn output_for(&self, connector: &str) -> Option<&OutputConfig> {
        self.outputs.get(connector)
    }

    /// Validate intent against a fresh hardware snapshot. Unknown/disconnected
    /// configured outputs are retained for re-plug but ignored in this plan.
    ///
    /// # Errors
    ///
    /// Returns the specific [`DisplayConfigError`] variant naming the first
    /// rule an enabled, attached output's configuration violates — no
    /// enabled output, more than one primary, an unsupported mode, scale,
    /// HDR or color profile, or an unresolved or cyclic mirror target.
    /// Allowing adaptive sync is never an error: it only engages where the
    /// sink and driver can do it.
    pub fn validate_for(&self, attached: &[OutputDescriptor]) -> Result<(), DisplayConfigError> {
        let names: BTreeSet<&str> = attached.iter().map(|o| o.connector.as_str()).collect();
        let live: Vec<(&OutputDescriptor, &OutputConfig)> = attached
            .iter()
            .filter_map(|d| self.outputs.get(&d.connector).map(|c| (d, c)))
            .collect();
        if !attached.is_empty() && !live.iter().any(|(_, c)| c.enabled) {
            return Err(DisplayConfigError::NoEnabledOutput);
        }
        if live.iter().filter(|(_, c)| c.enabled && c.primary).count() > 1 {
            return Err(DisplayConfigError::MultiplePrimary);
        }
        for (desc, cfg) in live {
            if !cfg.scale.is_finite() || !(0.5..=4.0).contains(&cfg.scale) {
                return Err(DisplayConfigError::InvalidScale {
                    output: desc.connector.clone(),
                });
            }
            if let Some(mode) = cfg.mode
                && !desc.modes.contains(&mode)
            {
                return Err(DisplayConfigError::UnsupportedMode {
                    output: desc.connector.clone(),
                });
            }
            if cfg.hdr && !desc.hdr {
                return Err(DisplayConfigError::UnsupportedHdr {
                    output: desc.connector.clone(),
                });
            }
            if let Some(profile) = &cfg.color_profile
                && !desc.color_profiles.contains(profile)
            {
                return Err(DisplayConfigError::UnsupportedColorProfile {
                    output: desc.connector.clone(),
                });
            }
            if let Some(target) = &cfg.mirror_of {
                if !names.contains(target.as_str()) {
                    return Err(DisplayConfigError::UnknownMirrorTarget {
                        output: desc.connector.clone(),
                        target: target.clone(),
                    });
                }
                let mut seen = BTreeSet::from([desc.connector.as_str()]);
                let mut cursor = target.as_str();
                while let Some(next) = self
                    .outputs
                    .get(cursor)
                    .and_then(|c| c.mirror_of.as_deref())
                {
                    if !seen.insert(cursor) || seen.contains(next) {
                        return Err(DisplayConfigError::MirrorCycle {
                            output: desc.connector.clone(),
                        });
                    }
                    cursor = next;
                }
                let Some(target_desc) = attached
                    .iter()
                    .find(|candidate| candidate.connector == *target)
                else {
                    continue;
                };
                let target_mode = self.outputs.get(target).and_then(|output| output.mode);
                // Tilo renders the shared viewport into each connector's
                // scanout independently. Mirroring therefore needs a common
                // pixel extent, not an identical timing: a 60.000 Hz laptop
                // panel and a 59.940 Hz USB-C sink can show the same viewport
                // at their own presentation cadences.
                let same_extent = |left: OutputMode, right: OutputMode| {
                    left.width == right.width && left.height == right.height
                };
                let compatible = match (cfg.mode, target_mode) {
                    (Some(source), Some(target)) => same_extent(source, target),
                    _ => desc.modes.iter().any(|source| {
                        target_desc
                            .modes
                            .iter()
                            .any(|target| same_extent(*source, *target))
                    }),
                };
                if !compatible {
                    return Err(DisplayConfigError::IncompatibleMirrorModes {
                        output: desc.connector.clone(),
                        target: target.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    pub fn load_for(set: &DisplaySet) -> Self {
        DisplayProfiles::load().layout_for(set).unwrap_or_default()
    }

    fn effective_over(set: &DisplaySet, committed: Self) -> Self {
        let Some(transaction) = DisplayTransaction::load() else {
            return committed;
        };
        if transaction.set.key != set.key {
            return committed;
        }
        match transaction.state {
            DisplayTransactionState::Requested
            | DisplayTransactionState::AwaitingConfirmation
            | DisplayTransactionState::ConfirmRequested => transaction.candidate,
            DisplayTransactionState::RevertRequested => transaction.previous,
            DisplayTransactionState::Confirmed
            | DisplayTransactionState::Reverted
            | DisplayTransactionState::Rejected => committed,
        }
    }

    pub fn save_for(&self, set: &DisplaySet) -> std::io::Result<()> {
        let mut profiles = DisplayProfiles::load();
        profiles.remember(set, self);
        profiles.save()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccelProfile {
    Flat,
    #[default]
    Adaptive,
}

pub const DEFAULT_TOUCHPAD_NATURAL_SCROLL: bool = true;
pub const DEFAULT_MOUSE_NATURAL_SCROLL: bool = false;
pub const TOUCHPAD_ENABLED_KEY: &str = "touchpad_enabled";
pub const TOUCHPAD_DISABLED_ON_EXTERNAL_MOUSE_KEY: &str = "touchpad_disabled_on_external_mouse";

pub const INPUT_SECTION: &str = "input";
pub const INPUT_DEVICE_SECTION: &str = "input_device";
pub const INPUT_SECTIONS: &[&str] = &[INPUT_SECTION, INPUT_DEVICE_SECTION];
pub const DISPLAY_SECTION: &str = "display";
pub const DISPLAY_PERSON_SECTION: &str = "display_person";

pub const TOUCHPAD_ENABLED: crate::Key<bool> =
    crate::Key::new(INPUT_DEVICE_SECTION, TOUCHPAD_ENABLED_KEY, || true);
pub const ROTATION_LOCK: crate::Key<bool> =
    crate::Key::new(DISPLAY_SECTION, "rotation_lock", || false);
pub const AUTO_BRIGHTNESS: crate::Key<bool> =
    crate::Key::new(DISPLAY_SECTION, "auto_brightness", || false);
pub const NIGHT_LIGHT: crate::Key<bool> =
    crate::Key::new(DISPLAY_PERSON_SECTION, "night_light", || false);
pub const NIGHT_LIGHT_TEMPERATURE: crate::Key<u32> =
    crate::Key::new(DISPLAY_PERSON_SECTION, "night_light_temperature", || 3_700);
pub const NIGHT_LIGHT_SCHEDULE: crate::Key<bool> =
    crate::Key::new(DISPLAY_PERSON_SECTION, "night_light_schedule", || false);

/// How a clickpad (a touchpad whose whole surface is the button) decides
/// which button a physical press means. libinput decides per device which of
/// these it supports; the compositor asks only for a supported one.
#[cfg_attr(feature = "model", derive(tilo_resource::Model))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum TouchpadClickMethod {
    /// The bottom strip is split into left, middle and right button areas.
    Areas,
    /// One finger is a left click, two a right click, three a middle click,
    /// wherever they rest.
    Clickfinger,
    /// Whatever libinput picks for the device (areas on most PC clickpads,
    /// finger count on Apple-style ones). Also what an unknown value reads
    /// as, so one odd string never discards the rest of the section.
    #[default]
    #[serde(other)]
    Default,
}

crate::read_through_json_value!(TouchpadClickMethod);

impl TouchpadClickMethod {
    pub const ALL: [Self; 3] = [Self::Default, Self::Areas, Self::Clickfinger];
}

/// When a touchpad produces scrolling instead of pointer motion.
#[cfg_attr(feature = "model", derive(tilo_resource::Model))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum TouchpadScrollMethod {
    /// One finger along the right or bottom edge scrolls.
    Edge,
    /// Two fingers moving together scroll; also what an unknown value reads
    /// as.
    #[default]
    #[serde(other)]
    TwoFinger,
}

crate::read_through_json_value!(TouchpadScrollMethod);

impl TouchpadScrollMethod {
    pub const ALL: [Self; 2] = [Self::TwoFinger, Self::Edge];
}

pub const SCROLL_SPEED_MIN: f64 = 0.25;
pub const SCROLL_SPEED_MAX: f64 = 4.0;

/// Clamp a persisted scroll multiplier into the supported range; anything
/// non-finite is the neutral `1.0`.
pub fn clamp_scroll_speed(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(SCROLL_SPEED_MIN, SCROLL_SPEED_MAX)
    } else {
        1.0
    }
}

/// The scroll multiplier for a `0.0 … 1.0` slider position. The scale is
/// logarithmic so the midpoint is exactly `1.0` and halving feels as large a
/// step as doubling.
pub fn scroll_speed_from_slider(position: f64) -> f64 {
    let position = if position.is_finite() {
        position.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let span = SCROLL_SPEED_MAX.log2();
    clamp_scroll_speed((span * (2.0 * position - 1.0)).exp2())
}

pub fn scroll_speed_to_slider(speed: f64) -> f64 {
    let span = SCROLL_SPEED_MAX.log2();
    f64::midpoint(clamp_scroll_speed(speed).log2() / span, 1.0).clamp(0.0, 1.0)
}

fn default_scroll_speed() -> f64 {
    1.0
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent input-device toggles serialised by field name; consumers in other \
              crates read and persist them directly"
)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichInputConfig {
    pub pointer_speed: f64,
    pub touchpad_pointer_speed: Option<f64>,
    pub mouse_pointer_speed: Option<f64>,
    pub touchpad_natural_scroll: bool,
    pub mouse_natural_scroll: bool,
    pub tap_to_click: bool,
    pub tap_drag: bool,
    pub tap_drag_lock: bool,
    pub disable_while_typing: bool,
    pub middle_emulation: bool,
    pub left_handed: bool,
    pub accel_profile: AccelProfile,
    pub key_repeat: f64,
    pub key_repeat_delay_ms: Option<u32>,
    pub key_repeat_rate_hz: Option<u32>,
    /// Active source id (`layout` or `layout:variant`). Kept under the
    /// historic key so a current compositor and older Settings builds agree
    /// on the user's primary layout.
    pub keyboard_layout: String,
    pub keyboard_layouts: Vec<String>,
    pub keyboard_model: String,
    #[serde(deserialize_with = "crate::keyboard_sources::lenient_profiles")]
    pub keyboard_assignments: BTreeMap<String, crate::keyboard_sources::KeyboardProfile>,
    pub compose_key: Option<String>,
    pub caps_lock: Option<String>,
    pub touchpad_gestures: bool,
    pub touchpad_click_method: TouchpadClickMethod,
    pub touchpad_scroll_method: TouchpadScrollMethod,
    #[serde(default = "default_scroll_speed")]
    pub scroll_speed: f64,
    #[serde(deserialize_with = "lenient_tablets")]
    pub tablets: BTreeMap<String, TabletConfig>,
}

impl Default for RichInputConfig {
    fn default() -> Self {
        Self {
            pointer_speed: 0.5,
            touchpad_pointer_speed: None,
            mouse_pointer_speed: None,
            touchpad_natural_scroll: DEFAULT_TOUCHPAD_NATURAL_SCROLL,
            mouse_natural_scroll: DEFAULT_MOUSE_NATURAL_SCROLL,
            tap_to_click: true,
            tap_drag: true,
            tap_drag_lock: false,
            disable_while_typing: true,
            middle_emulation: true,
            left_handed: false,
            accel_profile: AccelProfile::Adaptive,
            key_repeat: 0.5,
            key_repeat_delay_ms: None,
            key_repeat_rate_hz: None,
            keyboard_layout: "us".into(),
            keyboard_layouts: vec!["us".into()],
            keyboard_model: "pc105".into(),
            keyboard_assignments: BTreeMap::new(),
            compose_key: None,
            caps_lock: None,
            touchpad_gestures: true,
            touchpad_click_method: TouchpadClickMethod::Default,
            touchpad_scroll_method: TouchpadScrollMethod::TwoFinger,
            scroll_speed: default_scroll_speed(),
            tablets: BTreeMap::new(),
        }
    }
}

/// Maximum number of simultaneously compiled XKB groups. Four is XKB's
/// widely interoperable group limit (and is already more than most people
/// can switch between without losing track of the active source).
pub const MAX_KEYBOARD_INPUT_SOURCES: usize = 4;

/// Slowest repeat rate selectable by Tilo's single repeat-speed control.
/// Imported host settings may still preserve zero (repeat disabled) or a
/// higher exact rate until the person changes that control.
pub const KEY_REPEAT_SLIDER_MIN_HZ: u32 = 10;
pub const KEY_REPEAT_SLIDER_MAX_HZ: u32 = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyboardInputSource {
    pub id: String,
    pub layout: String,
    pub variant: Option<String>,
}

impl KeyboardInputSource {
    /// Parse `layout` or `layout:variant`. XKB names come from file names and
    /// symbol section identifiers, so accepting path punctuation or commas
    /// would turn one preference into extra rule components. The compositor
    /// validates independently even though Settings only offers installed
    /// catalogue entries.
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        let (layout, variant) = value
            .split_once(':')
            .map_or((value, None), |(layout, variant)| (layout, Some(variant)));
        if !valid_xkb_name(layout) || variant.is_some_and(|v| !valid_xkb_name(v)) {
            return None;
        }
        let variant = variant.map(str::to_string);
        let id = variant
            .as_deref()
            .map_or_else(|| layout.to_string(), |v| format!("{layout}:{v}"));
        Some(Self {
            id,
            layout: layout.to_string(),
            variant,
        })
    }
}

/// An input-method engine the user can pick as an input source, next to the
/// XKB layouts. Engines compose text (Chinese, Japanese, Korean) instead of
/// mapping one key to one character; the session's trusted input method
/// provides them. Only one engine owns the seat at a time, and it types on
/// the primary (first) keyboard layout of the source list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputMethodEngine {
    Rime,
    Anthy,
    Hangul,
}

/// Source ids naming an input-method engine start with this prefix. `/` is
/// never part of an XKB name, so an engine id cannot be mistaken for a layout.
pub const INPUT_METHOD_SOURCE_PREFIX: &str = "ime/";

impl InputMethodEngine {
    pub const ALL: [Self; 3] = [Self::Rime, Self::Anthy, Self::Hangul];

    pub fn name(self) -> &'static str {
        match self {
            Self::Rime => "rime",
            Self::Anthy => "anthy",
            Self::Hangul => "hangul",
        }
    }

    pub fn source_id(self) -> String {
        format!("{INPUT_METHOD_SOURCE_PREFIX}{}", self.name())
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rime => "Chinese (Simplified) — Rime",
            Self::Anthy => "Japanese — Anthy",
            Self::Hangul => "Korean — Hangul",
        }
    }

    pub fn is_installed(self) -> bool {
        std::path::Path::new("/usr/share/fcitx5/inputmethod")
            .join(format!("{}.conf", self.name()))
            .is_file()
    }

    pub fn from_source_id(id: &str) -> Option<Self> {
        let name = id.trim().strip_prefix(INPUT_METHOD_SOURCE_PREFIX)?;
        Self::ALL.into_iter().find(|engine| engine.name() == name)
    }
}

/// One entry of the ordered input-source list: an XKB layout or an
/// input-method engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputSource {
    Layout(KeyboardInputSource),
    InputMethod(InputMethodEngine),
}

impl InputSource {
    pub fn parse(value: &str) -> Option<Self> {
        if let Some(engine) = InputMethodEngine::from_source_id(value) {
            return Some(Self::InputMethod(engine));
        }
        KeyboardInputSource::parse(value).map(Self::Layout)
    }

    pub fn id(&self) -> String {
        match self {
            Self::Layout(source) => source.id.clone(),
            Self::InputMethod(engine) => engine.source_id(),
        }
    }
}

fn valid_xkb_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

impl RichInputConfig {
    pub fn load() -> Self {
        Self::from_section(&super::load_sections(INPUT_SECTIONS))
    }

    /// Parse the input section field by field: a missing or wrong-typed
    /// value only resets itself to its default. Old single-layout documents
    /// are then reconciled with the ordered source list, so
    /// `{"keyboard_layout":"de"}` becomes one German source instead of
    /// German plus the default US. A section that names no layout at all
    /// types the machine's own layout
    /// ([`crate::keyboard_sources::system_sources`]), not US.
    pub fn from_section(section: &serde_json::Map<String, serde_json::Value>) -> Self {
        Self::from_section_or(section, &crate::keyboard_sources::system_sources)
    }

    fn from_section_or(
        section: &serde_json::Map<String, serde_json::Value>,
        system: &dyn Fn() -> Vec<String>,
    ) -> Self {
        let Ok(serde_json::Value::Object(mut fields)) = serde_json::to_value(Self::default())
        else {
            return Self::default();
        };
        if !section.contains_key("keyboard_layouts") {
            fields.insert("keyboard_layouts".into(), serde_json::json!([]));
        }
        for (key, value) in section {
            let Some(previous) = fields.insert(key.clone(), value.clone()) else {
                fields.remove(key);
                continue;
            };
            if serde_json::from_value::<Self>(serde_json::Value::Object(fields.clone())).is_err() {
                fields.insert(key.clone(), previous);
            }
        }
        let mut config: Self =
            serde_json::from_value(serde_json::Value::Object(fields)).unwrap_or_default();
        config.scroll_speed = clamp_scroll_speed(config.scroll_speed);
        if !matches!(
            config.keyboard_model.as_str(),
            "pc104" | "pc105" | "jp106" | "kr106"
        ) {
            config.keyboard_model = "pc105".into();
        }
        let names_layout = section
            .get("keyboard_layout")
            .is_some_and(serde_json::Value::is_string)
            || section
                .get("keyboard_layouts")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|values| values.iter().any(serde_json::Value::is_string));
        if !names_layout {
            // Nobody chose a layout: type what the machine was set up with
            // (the installer's, localed's). Passing an explicit `us` here
            // would also stop libxkbcommon applying `XKB_DEFAULT_LAYOUT`.
            config.keyboard_layouts = system();
            config.keyboard_layout = config.keyboard_layouts.first().cloned().unwrap_or_default();
        }
        config.normalise_sources_or(&|| system().into_iter().next());
        config
    }

    /// Reconcile the active source with the ordered list. A document that
    /// names no usable layout falls back to the machine's primary layout
    /// ([`crate::keyboard_sources::fallback_layout`]).
    pub fn normalise_sources(&mut self) {
        self.normalise_sources_or(&|| Some(crate::keyboard_sources::fallback_layout()));
    }

    fn normalise_sources_or(&mut self, fallback: &dyn Fn() -> Option<String>) {
        let fallback = || {
            fallback()
                .filter(|id| KeyboardInputSource::parse(id).is_some())
                .unwrap_or_else(|| "us".into())
        };
        let active = InputSource::parse(&self.keyboard_layout);
        let mut sources = Vec::<String>::new();
        let mut layouts = 0_usize;
        for source in &self.keyboard_layouts {
            let Some(source) = InputSource::parse(source) else {
                continue;
            };
            let id = source.id();
            if sources.contains(&id) {
                continue;
            }
            if matches!(source, InputSource::Layout(_)) {
                if layouts == MAX_KEYBOARD_INPUT_SOURCES {
                    continue;
                }
                layouts = layouts.saturating_add(1);
            }
            sources.push(id);
        }
        let active = match active {
            Some(source) if sources.contains(&source.id()) => source.id(),
            Some(InputSource::Layout(source)) => {
                if layouts == MAX_KEYBOARD_INPUT_SOURCES
                    && let Some(last) = sources
                        .iter()
                        .rposition(|id| InputMethodEngine::from_source_id(id).is_none())
                {
                    sources.remove(last);
                }
                sources.insert(0, source.id.clone());
                source.id
            }
            Some(InputSource::InputMethod(engine)) => {
                sources.push(engine.source_id());
                engine.source_id()
            }
            None => sources.first().cloned().unwrap_or_else(fallback),
        };
        if !sources
            .iter()
            .any(|id| InputMethodEngine::from_source_id(id).is_none())
        {
            sources.insert(0, fallback());
        }
        self.keyboard_layout = active;
        self.keyboard_layouts = sources;
    }

    /// The XKB layouts of the source list, in order: the groups the keymap
    /// is compiled from. Input-method engines are not XKB groups.
    pub fn sources(&self) -> Vec<KeyboardInputSource> {
        self.keyboard_layouts
            .iter()
            .filter_map(|value| match InputSource::parse(value)? {
                InputSource::Layout(source) => Some(source),
                InputSource::InputMethod(_) => None,
            })
            .collect()
    }

    pub fn select_next_source(&mut self) -> Option<usize> {
        if self.keyboard_layouts.len() < 2 {
            return None;
        }
        let next = self
            .active_source_index()
            .saturating_add(1)
            .checked_rem(self.keyboard_layouts.len())?;
        self.keyboard_layout = self.keyboard_layouts.get(next)?.clone();
        Some(next)
    }

    pub fn active_source_index(&self) -> usize {
        self.keyboard_layouts
            .iter()
            .position(|id| id == &self.keyboard_layout)
            .unwrap_or(0)
    }

    pub fn active_layout_index(&self) -> usize {
        self.sources()
            .iter()
            .position(|source| source.id == self.keyboard_layout)
            .unwrap_or(0)
    }

    pub fn active_input_method(&self) -> Option<InputMethodEngine> {
        InputMethodEngine::from_source_id(&self.keyboard_layout)
    }

    /// Whether `id` may join the list: layouts are bounded by the XKB group
    /// limit, engines only by being distinct.
    pub fn can_add_source(&self, id: &str) -> bool {
        match InputSource::parse(id) {
            None => false,
            Some(source) if self.keyboard_layouts.contains(&source.id()) => false,
            Some(InputSource::InputMethod(_)) => true,
            Some(InputSource::Layout(_)) => self.sources().len() < MAX_KEYBOARD_INPUT_SOURCES,
        }
    }

    /// XKB option fragments owned by this preference section. No XKB group
    /// toggle: switching sources is the compositor's rebindable
    /// input-source shortcut, which persists the choice and shows it —
    /// an XKB toggle would switch silently, forget it on reload, and
    /// collide with Alt+Shift+Tab. A Caps Lock remap yields to Compose on
    /// Caps Lock, the more specific choice.
    pub fn xkb_options(&self) -> Vec<String> {
        let mut options = Vec::new();
        if self.compose_key.as_deref() != Some("caps")
            && let Some(option) = match self.caps_lock.as_deref() {
                Some("ctrl") => Some("ctrl:nocaps"),
                Some("escape") => Some("caps:escape"),
                Some("backspace") => Some("caps:backspace"),
                _ => None,
            }
        {
            options.push(option.into());
        }
        if let Some(option) = match self.compose_key.as_deref() {
            Some("ralt") => Some("compose:ralt"),
            Some("menu") => Some("compose:menu"),
            Some("caps") => Some("compose:caps"),
            Some("rwin") => Some("compose:rwin"),
            Some("lwin") => Some("compose:lwin"),
            _ => None,
        } {
            options.push(option.into());
        }
        options
    }
}

/// The one table of the desktop's rebindable actions: each row is the
/// variant, its id, its category and home, the published action it runs and
/// the chord it answers by default. The enum, [`ShortcutAction::ALL`], ids,
/// label keys, actions, homes, categories and default chords all come from
/// the rows, so a shortcut is added, moved or rebound in one place.
macro_rules! shortcut_actions {
    ($count:literal; $(
        $(#[$meta:meta])*
        $variant:ident => $id:literal, $category:ident, $home:ident, $action:expr, $chord:expr $(,)?
    );* $(;)?) => {
        /// A desktop action a shortcut can run.
        #[cfg_attr(feature = "model", derive(tilo_resource::JsonSchema))]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(remote = "Self", rename_all = "snake_case")]
        pub enum ShortcutAction {
            $($(#[$meta])* $variant,)*
        }

        crate::read_through_json_value!(ShortcutAction);

        impl ShortcutAction {
            pub const ALL: [Self; $count] = [$(Self::$variant),*];

            #[must_use]
            pub const fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id,)*
                }
            }

            #[must_use]
            pub fn from_id(id: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|action| action.id() == id)
            }

            #[must_use]
            pub fn label_key(self) -> String {
                format!("shortcut-name-{}", self.id())
            }

            #[must_use]
            pub const fn action(self) -> Option<(&'static str, &'static str)> {
                match self {
                    $(Self::$variant => $action,)*
                }
            }

            /// Which side of the desktop carries this shortcut out
            /// ([`ShortcutHome`]): its own windows and strips, or the session
            /// under them the device, its surfaces and its people.
            #[must_use]
            pub const fn home(self) -> ShortcutHome {
                match self {
                    $(Self::$variant => ShortcutHome::$home,)*
                }
            }

            #[must_use]
            pub const fn category(self) -> ShortcutCategory {
                match self {
                    $(Self::$variant => ShortcutCategory::$category,)*
                }
            }
        }

        pub(crate) fn default_shortcut_bindings() -> BTreeMap<ShortcutAction, KeyChord> {
            [
                $((ShortcutAction::$variant, $chord),)*
            ]
            .into_iter()
            .collect()
        }
    };
}

#[rustfmt::skip]
shortcut_actions! {
    65;

    Search => "search", System, Session, None, default_chord(&["Super"], "space");

    WorkspaceOverview => "workspace-overview", System, Shell, Some(("actions", "overview.toggle")), default_chord(&["Super"], "tab");

    Lock => "lock", System, Session, Some(("session", "lock")), default_chord(&["Super"], "l");

    QuickSettings => "quick-settings", System, Session, Some(("actions", "quick-settings.open")), default_chord(&["Super"], "q");

    /// A physical question-mark press reports the shifted slash key plus
    /// Shift, so the default is that chord rather than a bare slash.
    ShortcutHelp => "shortcut-help", System, Session, Some(("actions", "shortcut-help.toggle")), default_chord(&["Shift", "Super"], "/");

    // Spatial arrows are the always-visible desktop model. Alt+Tab remains
    // an immutable conventional ring alias in the shell.
    FocusPreviousWindow => "focus-previous-window", Navigation, Shell, None, default_chord(&["Super"], "left");
    FocusNextWindow => "focus-next-window", Navigation, Shell, None, default_chord(&["Super"], "right");

    // Ctrl+Tab and Ctrl+Shift+Tab belong to the focused app first: browsers,
    // editors and terminals switch their own tabs with them, and a Tilo app
    // hands them to the window group only when no widget used them
    // (`ui::shell_tabs`). Super on top of the same chord is the desktop's
    // and works whatever the app is. Plain Super+Tab is the overview.
    PreviousTab => "previous-tab", Navigation, Shell, Some(("actions", "tab.previous")), default_chord(&["Ctrl", "Shift", "Super"], "tab");
    NextTab => "next-tab", Navigation, Shell, Some(("actions", "tab.next")), default_chord(&["Ctrl", "Super"], "tab");

    /// Show the focused tab's shell context menu.
    TabMenu => "tab-menu", Windows, Session, Some(("actions", "tab.menu")), default_chord(&["Super"], "f10");

    // Super+Up/Down are the Windows and GNOME maximize and restore. Strips
    // are one level out, on Ctrl+Super; Shift carries the focused group the
    // same way (docs/architecture/window-management.md).
    PreviousStrip => "previous-strip", Navigation, Shell, Some(("actions", "strip.focus-previous")), default_chord(&["Ctrl", "Super"], "up");
    NextStrip => "next-strip", Navigation, Shell, Some(("actions", "strip.focus-next")), default_chord(&["Ctrl", "Super"], "down");
    PreviousWorkspace => "previous-workspace", Navigation, Shell, Some(("actions", "workspace.previous")), default_chord(&["Super"], "pageup");
    NextWorkspace => "next-workspace", Navigation, Shell, Some(("actions", "workspace.next")), default_chord(&["Super"], "pagedown");

    ToggleMaximize => "toggle-maximize", Windows, Shell, Some(("actions", "group.toggle-maximize")), default_chord(&["Super"], "m");
    /// Maximize the focused window group; nothing when it already is.
    MaximizeWindow => "maximize-window", Windows, Shell, Some(("actions", "group.maximize")), default_chord(&["Super"], "up");
    /// Restore the focused window group from maximized; nothing when it is not maximized.
    RestoreWindow => "restore-window", Windows, Shell, Some(("actions", "group.restore")), default_chord(&["Super"], "down");
    DetachTab => "detach-tab", Windows, Shell, None, default_chord(&["Shift", "Super"], "enter");
    AttachTabLeft => "attach-tab-left", Windows, Shell, None, default_chord(&["Super"], "[");
    AttachTabRight => "attach-tab-right", Windows, Shell, None, default_chord(&["Super"], "]");
    MoveGroupLeft => "move-group-left", Windows, Shell, Some(("actions", "group.move-left")), default_chord(&["Shift", "Super"], "left");
    MoveGroupRight => "move-group-right", Windows, Shell, Some(("actions", "group.move-right")), default_chord(&["Shift", "Super"], "right");
    /// Carry the focused window group, whole, into the strip above.
    MoveGroupToPreviousStrip => "move-group-to-previous-strip", Windows, Shell, Some(("actions", "group.move-to-strip-previous")), default_chord(&["Ctrl", "Shift", "Super"], "up");
    /// Carry the focused window group, whole, into the strip below.
    MoveGroupToNextStrip => "move-group-to-next-strip", Windows, Shell, Some(("actions", "group.move-to-strip-next")), default_chord(&["Ctrl", "Shift", "Super"], "down");
    /// Move the focused window group onto the display to the left of its
    /// own (the previous one in reading order).
    MoveGroupToPreviousDisplay => "move-group-to-previous-display", Windows, Shell, Some(("actions", "group.move-to-display-previous")), default_chord(&["Ctrl", "Shift", "Super"], "left");
    /// Move the focused window group onto the display to the right of its
    /// own (the next one in reading order). Super+Shift+arrows already
    /// reorder within a display; Ctrl widens the gesture to its neighbour.
    MoveGroupToNextDisplay => "move-group-to-next-display", Windows, Shell, Some(("actions", "group.move-to-display-next")), default_chord(&["Ctrl", "Shift", "Super"], "right");
    ResizeNarrower => "resize-narrower", Windows, Shell, Some(("actions", "group.narrower")), default_chord(&["Super"], "-");
    ResizeWider => "resize-wider", Windows, Shell, Some(("actions", "group.wider")), default_chord(&["Super"], "=");

    // Restore the most recently closed frame in this workspace, as Super+T
    // adds one and Super+W closes one. Ctrl+Shift+T stays the focused app's
    // and reopens a tab only where the app left it unhandled
    // (`ui::shell_tabs`).
    /// Bring back the most recently closed tab in the current workspace.
    ReopenClosedTab => "reopen-closed-tab", Windows, Shell, Some(("actions", "tab.reopen")), default_chord(&["Shift", "Super"], "t");

    /// Focus the Nth window group of the current strip (Ctrl+Super+1 … Ctrl+Super+9).
    FocusGroup1 => "focus-group-1", Navigation, Shell, None, default_chord(&["Ctrl", "Super"], "1");
    FocusGroup2 => "focus-group-2", Navigation, Shell, None, default_chord(&["Ctrl", "Super"], "2");
    FocusGroup3 => "focus-group-3", Navigation, Shell, None, default_chord(&["Ctrl", "Super"], "3");
    FocusGroup4 => "focus-group-4", Navigation, Shell, None, default_chord(&["Ctrl", "Super"], "4");
    FocusGroup5 => "focus-group-5", Navigation, Shell, None, default_chord(&["Ctrl", "Super"], "5");
    FocusGroup6 => "focus-group-6", Navigation, Shell, None, default_chord(&["Ctrl", "Super"], "6");
    FocusGroup7 => "focus-group-7", Navigation, Shell, None, default_chord(&["Ctrl", "Super"], "7");
    FocusGroup8 => "focus-group-8", Navigation, Shell, None, default_chord(&["Ctrl", "Super"], "8");
    FocusGroup9 => "focus-group-9", Navigation, Shell, None, default_chord(&["Ctrl", "Super"], "9");

    /// Go to the Nth strip of the workspace, counting from the top
    /// (Super+1 … Super+9).
    FocusStrip1 => "focus-strip-1", Navigation, Shell, None, default_chord(&["Super"], "1");
    FocusStrip2 => "focus-strip-2", Navigation, Shell, None, default_chord(&["Super"], "2");
    FocusStrip3 => "focus-strip-3", Navigation, Shell, None, default_chord(&["Super"], "3");
    FocusStrip4 => "focus-strip-4", Navigation, Shell, None, default_chord(&["Super"], "4");
    FocusStrip5 => "focus-strip-5", Navigation, Shell, None, default_chord(&["Super"], "5");
    FocusStrip6 => "focus-strip-6", Navigation, Shell, None, default_chord(&["Super"], "6");
    FocusStrip7 => "focus-strip-7", Navigation, Shell, None, default_chord(&["Super"], "7");
    FocusStrip8 => "focus-strip-8", Navigation, Shell, None, default_chord(&["Super"], "8");
    FocusStrip9 => "focus-strip-9", Navigation, Shell, None, default_chord(&["Super"], "9");

    OpenFiles => "open-files", Apps, Shell, None, default_chord(&["Super"], "e");
    OpenTerminal => "open-terminal", Apps, Shell, Some(("actions", "window.new.terminal")), default_chord(&["Ctrl", "Alt"], "t");

    ClipboardHistory => "clipboard-history", System, Session, Some(("actions", "quick-settings.clipboard")), default_chord(&["Super"], "v");
    // Super+N already opens an app as an adjacent window, so the
    // notification list takes Windows' other Action Center key.
    Notifications => "notifications", System, Session, Some(("actions", "notifications.open")), default_chord(&["Super"], "a");
    ToggleFullscreen => "toggle-fullscreen", Windows, Shell, Some(("actions", "group.fullscreen")), default_chord(&["Super"], "f");

    // GNOME's and Windows' magnifier keys (Super+Alt+8, Super+Plus); Super+=
    // and Super+- already resize windows, so the zoom keys carry Alt.
    ToggleMagnifier => "toggle-magnifier", Accessibility, Session, Some(("actions", "magnifier.toggle")), default_chord(&["Alt", "Super"], "8");
    MagnifierZoomIn => "magnifier-zoom-in", Accessibility, Session, Some(("actions", "magnifier.zoom-in")), default_chord(&["Alt", "Super"], "=");
    MagnifierZoomOut => "magnifier-zoom-out", Accessibility, Session, Some(("actions", "magnifier.zoom-out")), default_chord(&["Alt", "Super"], "-");

    // The session action sheet: the chord every PC user tries when
    // something has hung.
    PowerMenu => "power-menu", System, Session, None, default_chord(&["Ctrl", "Alt"], "delete");

    // Super+Space is global search; the Alt-modified chord is the nearest
    // free spelling of the GNOME/Windows convention.
    /// Switch to the next keyboard input source.
    NextInputSource => "next-input-source", System, Session, Some(("actions", "input.source.next")), default_chord(&["Alt", "Super"], "space");

    // Windows' emoji panel key; GNOME uses Super+. for the same.
    /// Open the emoji picker over the focused text field.
    EmojiPicker => "emoji-picker", System, Shell, Some(("actions", "emoji.picker")), default_chord(&["Super"], ".");

    /// Ask an agent about what is selected in the focused window, in the
    /// quick composer seeded with that selection.
    AskAgent => "ask-agent", System, Session, None, default_chord(&["Super"], "c");
    /// Say something beside the pointer, to the people in the window under
    /// it (cursor chat), wherever the keyboard is; a bare "/" opens it only
    /// where the focused widget takes no text.
    SaySomething => "say-something", System, Session, None, default_chord(&["Super"], "/");
    /// Point at what is not working and report it (the feedback picker).
    ReportProblem => "report-problem", System, Session, Some(("actions", "feedback.point")), default_chord(&["Super"], "r");

    DictationToggle => "dictation-toggle", Accessibility, Session, None, default_chord(&["Shift", "Super"], "d");
    DictationFinish => "dictation-finish", Accessibility, Session, None, default_chord(&["Alt", "Super"], "d");
    DictationCancel => "dictation-cancel", Accessibility, Session, None, default_chord(&["Shift", "Super"], "escape");

    // Next to Super+F, which covers the display with the window: this lifts
    // it out of its strip instead.
    /// Lift the focused window above the shell, or put it back into its
    /// strip.
    ToggleFloat => "toggle-float", Windows, Shell, None, default_chord(&["Shift", "Super"], "f");
}
impl ShortcutAction {
    /// The strip a `FocusStripN` action goes to, counting from 0 at the top.
    #[must_use]
    pub fn focus_strip_index(self) -> Option<usize> {
        self.id()
            .strip_prefix("focus-strip-")?
            .parse::<usize>()
            .ok()?
            .checked_sub(1)
    }
}

/// A stable, per-user identifier for a control that may appear in Quick
/// Settings.  The compositor deliberately persists identifiers rather than
/// a rendered grid: availability is a property of the current machine while
/// the person's ordering is durable intent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickSettingsControl {
    Wifi,
    Bluetooth,
    Vpn,
    NightLight,
    AirplaneMode,
    MobileData,
    DoNotDisturb,
    /// Stop a convertible's screen following the device. Shown only where
    /// an accelerometer exists.
    RotationLock,
    PowerMode,
}

impl QuickSettingsControl {
    /// The everyday controls, two to a row. Each shows only where this
    /// machine has what it controls (a VPN profile, an accelerometer, a
    /// radio, a power daemon), so a desktop sees fewer; a panel taller than
    /// its display scrolls rather than dropping any.
    pub const DEFAULT: [Self; 8] = [
        Self::Wifi,
        Self::Bluetooth,
        Self::Vpn,
        Self::DoNotDisturb,
        Self::NightLight,
        Self::AirplaneMode,
        Self::PowerMode,
        Self::RotationLock,
    ];

    /// Every control, in the order the editor offers the ones not shown.
    pub const ALL: [Self; 9] = [
        Self::Wifi,
        Self::Bluetooth,
        Self::Vpn,
        Self::DoNotDisturb,
        Self::NightLight,
        Self::AirplaneMode,
        Self::PowerMode,
        Self::RotationLock,
        Self::MobileData,
    ];

    pub fn required(self) -> bool {
        matches!(self, Self::Wifi)
    }
}

/// The Quick Settings panel's controls, in the person's order, stored in the shared settings
/// document.
///
/// Missing, unknown and duplicate values are normalised on load.  This both
/// migrates the old fixed dashboard (which saved no controls) and
/// lets later releases add controls without corrupting an older layout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickSettingsConfig {
    /// A control a later release added and this one does not know is
    /// skipped, never a reason to drop every control.
    #[serde(deserialize_with = "known_controls")]
    pub controls: Vec<QuickSettingsControl>,
}

fn known_controls<'de, D>(deserializer: D) -> Result<Vec<QuickSettingsControl>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(values
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

impl Default for QuickSettingsConfig {
    fn default() -> Self {
        Self {
            controls: QuickSettingsControl::DEFAULT.to_vec(),
        }
    }
}

impl QuickSettingsConfig {
    #[must_use]
    pub fn normalised(mut self) -> Self {
        let mut seen = BTreeSet::new();
        self.controls.retain(|control| seen.insert(*control));
        if !self.controls.contains(&QuickSettingsControl::Wifi) {
            self.controls.insert(0, QuickSettingsControl::Wifi);
        }
        self
    }

    pub fn load() -> Self {
        Self::from_section(super::load_section("quick_settings"))
    }

    pub fn load_in(source: &dyn crate::SettingsSource) -> Self {
        Self::from_section(super::load_section_in(source, "quick_settings"))
    }

    fn from_section(section: serde_json::Map<String, serde_json::Value>) -> Self {
        serde_json::from_value::<Self>(serde_json::Value::Object(section))
            .unwrap_or_default()
            .normalised()
    }

    pub fn save(&self) -> std::io::Result<()> {
        super::update_section("quick_settings", self.section()?)
    }

    pub fn save_in(&self, source: &dyn crate::SettingsSource) -> std::io::Result<()> {
        source.update_section("quick_settings", self.section()?)
    }

    fn section(&self) -> std::io::Result<serde_json::Map<String, serde_json::Value>> {
        let value =
            serde_json::to_value(self.clone().normalised()).map_err(std::io::Error::other)?;
        Ok(value.as_object().cloned().unwrap_or_default())
    }
}

#[cfg(test)]
mod quick_settings_tests {
    use super::{QuickSettingsConfig, QuickSettingsControl};

    #[test]
    fn quick_settings_order_dedupes_persists_and_keeps_recovery_controls() {
        {
            let config = QuickSettingsConfig {
                controls: vec![
                    QuickSettingsControl::NightLight,
                    QuickSettingsControl::NightLight,
                ],
            }
            .normalised();
            assert_eq!(
                config.controls,
                vec![QuickSettingsControl::Wifi, QuickSettingsControl::NightLight]
            );
        }
        {
            let config = QuickSettingsConfig::from_section(
                serde_json::json!({"controls": ["night_light", "teleporter", "wifi"]})
                    .as_object()
                    .unwrap()
                    .clone(),
            );
            assert_eq!(
                config.controls,
                vec![QuickSettingsControl::NightLight, QuickSettingsControl::Wifi]
            );
        }
        {
            let temp = crate::test_dir();
            let store = crate::profile(temp.path());
            crate::SettingsSource::update_section(
                &*store,
                "appearance",
                serde_json::json!({"theme": "dark"})
                    .as_object()
                    .unwrap()
                    .clone(),
            )
            .unwrap();
            let expected = QuickSettingsConfig {
                controls: vec![
                    QuickSettingsControl::NightLight,
                    QuickSettingsControl::Wifi,
                    QuickSettingsControl::Bluetooth,
                ],
            };
            expected.save_in(&*store).unwrap();

            assert_eq!(QuickSettingsConfig::load_in(&*store), expected);
            assert_eq!(
                crate::SettingsSource::load(&*store)["appearance"]["theme"],
                serde_json::json!("dark")
            );
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct KeyChord {
    pub modifiers: BTreeSet<String>,
    pub key: String,
}

impl KeyChord {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut parts: Vec<_> = text
            .split('+')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        let key = parts.pop().ok_or("shortcut is empty")?;
        if key.contains(char::is_whitespace) {
            return Err("key must be one key");
        }
        let mut modifiers = BTreeSet::new();
        for part in parts {
            let canonical = match part.to_ascii_lowercase().as_str() {
                "super" | "meta" | "cmd" => "Super",
                "ctrl" | "control" => "Ctrl",
                "alt" => "Alt",
                "shift" => "Shift",
                _ => return Err("unknown modifier"),
            };
            if !modifiers.insert(canonical.into()) {
                return Err("duplicate modifier");
            }
        }
        if modifiers.is_empty() && key.len() == 1 {
            return Err("printable shortcuts need a modifier");
        }
        Ok(Self {
            modifiers,
            key: key.to_ascii_lowercase(),
        })
    }

    /// `F1` and Print Screen are compositor safety/help controls, never
    /// editable application-navigation bindings.
    pub fn is_reserved_system_key(&self) -> bool {
        matches!(self.key.as_str(), "f1" | "printscreen")
    }

    fn is_valid_configurable(&self) -> bool {
        let valid_modifiers = self
            .modifiers
            .iter()
            .all(|modifier| matches!(modifier.as_str(), "Super" | "Ctrl" | "Alt" | "Shift"));
        let printable_without_modifier = self.modifiers.is_empty() && self.key.chars().count() == 1;
        valid_modifiers
            && !self.key.is_empty()
            && !self.key.contains(char::is_whitespace)
            && !self.is_reserved_system_key()
            && !printable_without_modifier
    }

    pub fn display(&self) -> String {
        let key = match self.key.as_str() {
            "left" => "Left",
            "right" => "Right",
            "up" => "Up",
            "down" => "Down",
            "pageup" => "Page Up",
            "pagedown" => "Page Down",
            "tab" => "Tab",
            "enter" => "Enter",
            "escape" => "Escape",
            "space" => "Space",
            "delete" => "Delete",
            "f1" => "F1",
            "f10" => "F10",
            other => other,
        };
        ["Super", "Ctrl", "Alt", "Shift"]
            .into_iter()
            .filter(|modifier| self.modifiers.contains(*modifier))
            .map(str::to_string)
            .chain(std::iter::once(key.to_string()))
            .collect::<Vec<_>>()
            .join("+")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutConfig {
    pub bindings: BTreeMap<ShortcutAction, KeyChord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionChord>,
    /// The apps' commands the person moved off the keys their app puts them on: every app's
    /// window matches a command's press by the chord here, so one table answers for every app.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<CommandChord>,
}

/// One app command the person moved: the action an app publishes on a chord of its own (`key:`
/// on a tilolang action), now on `chord`, or on no keys at all.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CommandChord {
    /// The app, by its package id (`so.tilo.mail`).
    pub app: String,
    /// The action's id, as the app publishes it.
    pub action: String,
    /// The keys it is on now; `None` takes it off every key.
    #[serde(default)]
    pub chord: Option<KeyChord>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ActionChordTarget {
    pub provider: String,
    pub resource: String,
    pub action: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionChord {
    pub chord: KeyChord,
    pub target: ActionChordTarget,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutConfigError {
    ReservedSystemKey,
    InvalidChord,
    Conflict(ShortcutAction),
    Fixed(&'static str),
    TakenByAction,
    /// Another command of the same app is on the chord.
    TakenByCommand,
}

impl std::fmt::Display for ShortcutConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReservedSystemKey => {
                f.write_str("F1 and Print Screen are reserved by the desktop")
            }
            Self::InvalidChord => f.write_str("that chord is not supported"),
            Self::Conflict(action) => write!(f, "the chord is already bound to {action:?}"),
            Self::Fixed(id) => write!(f, "the chord is the desktop's fixed shortcut `{id}`"),
            Self::TakenByAction => f.write_str("the chord already runs another action"),
            Self::TakenByCommand => {
                f.write_str("the chord already runs another of the app's commands")
            }
        }
    }
}

impl std::error::Error for ShortcutConfigError {}

impl Default for ShortcutConfig {
    fn default() -> Self {
        Self {
            bindings: default_shortcut_bindings(),
            actions: Vec::new(),
            commands: Vec::new(),
        }
    }
}

fn default_chord(modifiers: &[&str], key: &str) -> KeyChord {
    KeyChord {
        modifiers: modifiers
            .iter()
            .map(|modifier| (*modifier).to_string())
            .collect(),
        key: key.to_string(),
    }
}

impl ShortcutConfig {
    /// Validate an already assembled table before it becomes live runtime
    /// state.  Unlike [`Self::load`], this rejects rather than repairs so a
    /// caller cannot install ambiguous ownership in a running session.
    /// # Errors
    ///
    /// Returns an error when a chord is invalid or reserved, or when two
    /// actions claim the same chord.
    pub fn validate(&self) -> Result<(), ShortcutConfigError> {
        let mut seen = BTreeMap::<&KeyChord, ShortcutAction>::new();
        for (action, chord) in &self.bindings {
            if chord.is_reserved_system_key() {
                return Err(ShortcutConfigError::ReservedSystemKey);
            }
            if !chord.is_valid_configurable() {
                return Err(ShortcutConfigError::InvalidChord);
            }
            if let Some(other) = seen.insert(chord, *action) {
                return Err(ShortcutConfigError::Conflict(other));
            }
        }
        for (index, bound) in self.actions.iter().enumerate() {
            self.check_action_chord(&bound.chord, Some(&bound.target))?;
            if self
                .actions
                .iter()
                .skip(index.saturating_add(1))
                .any(|other| other.target == bound.target)
            {
                return Err(ShortcutConfigError::TakenByAction);
            }
        }
        Ok(())
    }

    pub fn check_action_chord(
        &self,
        chord: &KeyChord,
        target: Option<&ActionChordTarget>,
    ) -> Result<(), ShortcutConfigError> {
        if chord.is_reserved_system_key() {
            return Err(ShortcutConfigError::ReservedSystemKey);
        }
        if !chord.is_valid_configurable() {
            return Err(ShortcutConfigError::InvalidChord);
        }
        if let Some(fixed) = crate::keyboard_shortcuts::desktop_owner(chord) {
            return Err(ShortcutConfigError::Fixed(fixed.id));
        }
        if let Some((action, _)) = self.bindings.iter().find(|(_, bound)| *bound == chord) {
            return Err(ShortcutConfigError::Conflict(*action));
        }
        if self
            .actions
            .iter()
            .any(|bound| bound.chord == *chord && Some(&bound.target) != target)
        {
            return Err(ShortcutConfigError::TakenByAction);
        }
        Ok(())
    }

    pub fn set_action(
        &mut self,
        chord: KeyChord,
        target: ActionChordTarget,
        label: impl Into<String>,
    ) -> Result<(), ShortcutConfigError> {
        self.check_action_chord(&chord, Some(&target))?;
        self.actions.retain(|bound| bound.target != target);
        self.actions.push(ActionChord {
            chord,
            target,
            label: label.into(),
        });
        Ok(())
    }

    pub fn remove_action(&mut self, target: &ActionChordTarget) -> bool {
        let before = self.actions.len();
        self.actions.retain(|bound| bound.target != *target);
        self.actions.len() != before
    }

    /// Put `app`'s command `action` on `chord`, or on no keys with `None`. A chord the desktop,
    /// a chord that runs an action or another of the app's moved commands holds is refused,
    /// and nothing changes.
    ///
    /// # Errors
    /// Why the chord cannot be the command's.
    pub fn set_command(
        &mut self,
        app: &str,
        action: &str,
        chord: Option<KeyChord>,
    ) -> Result<(), ShortcutConfigError> {
        if let Some(chord) = &chord {
            self.check_action_chord(chord, None)?;
            if self.commands.iter().any(|bound| {
                bound.app == app && bound.action != action && bound.chord.as_ref() == Some(chord)
            }) {
                return Err(ShortcutConfigError::TakenByCommand);
            }
        }
        self.commands
            .retain(|bound| !(bound.app == app && bound.action == action));
        self.commands.push(CommandChord {
            app: app.to_owned(),
            action: action.to_owned(),
            chord,
        });
        self.commands.sort();
        Ok(())
    }

    /// Put `app`'s command `action` back on the keys its app gives it. Whether it was moved.
    pub fn reset_command(&mut self, app: &str, action: &str) -> bool {
        let before = self.commands.len();
        self.commands
            .retain(|bound| !(bound.app == app && bound.action == action));
        self.commands.len() != before
    }

    /// The commands of `app` the person moved, each with the keys it is on now.
    pub fn commands_of<'a>(&'a self, app: &'a str) -> impl Iterator<Item = &'a CommandChord> {
        self.commands.iter().filter(move |bound| bound.app == app)
    }

    #[must_use]
    pub fn action_for(&self, chord: &KeyChord) -> Option<&ActionChord> {
        self.actions.iter().find(|bound| bound.chord == *chord)
    }

    pub fn set(
        &mut self,
        action: ShortcutAction,
        chord: KeyChord,
    ) -> Result<(), ShortcutConfigError> {
        let defaults = Self::default();
        if chord.is_reserved_system_key() {
            return Err(ShortcutConfigError::ReservedSystemKey);
        }
        if !chord.is_valid_configurable() {
            return Err(ShortcutConfigError::InvalidChord);
        }
        if let Some((other, _)) = self
            .bindings
            .iter()
            .find(|(a, c)| **a != action && **c == chord)
        {
            return Err(ShortcutConfigError::Conflict(*other));
        }
        if defaults.bindings.get(&action) != Some(&chord)
            && let Some(fixed) = crate::keyboard_shortcuts::desktop_owner(&chord)
        {
            return Err(ShortcutConfigError::Fixed(fixed.id));
        }
        if self.actions.iter().any(|bound| bound.chord == chord) {
            return Err(ShortcutConfigError::TakenByAction);
        }
        self.bindings.insert(action, chord);
        Ok(())
    }
    pub fn load() -> Self {
        Self::from_section(super::load_section("shortcuts"))
    }

    pub fn load_in(source: &dyn crate::SettingsSource) -> Self {
        Self::from_section(super::load_section_in(source, "shortcuts"))
    }

    pub fn from_section(section: serde_json::Map<String, serde_json::Value>) -> Self {
        let loaded: Self =
            serde_json::from_value(serde_json::Value::Object(section)).unwrap_or_default();
        Self::normalise(loaded)
    }

    /// Deterministically repairs manual/corrupt persisted state: begin with
    /// defaults, then accept a stored override only when it is a valid,
    /// non-reserved, non-conflicting chord.  Bad entries fall back to their
    /// default instead of leaving ambiguous client ownership.
    #[must_use]
    pub fn normalise(loaded: Self) -> Self {
        let defaults = Self::default();
        let mut effective = defaults.clone();
        for (action, chord) in loaded.bindings {
            if !chord.is_valid_configurable() || defaults.shadows(action, &chord) {
                continue;
            }
            effective.bindings.remove(&action);
            if effective
                .bindings
                .values()
                .any(|existing| existing == &chord)
            {
                if let Some(default) = defaults.bindings.get(&action) {
                    effective.bindings.insert(action, default.clone());
                }
                continue;
            }
            effective.bindings.insert(action, chord);
        }
        for bound in loaded.actions {
            // The same rule as a live edit: an action chord never takes a
            // desktop chord, and the first binding of a chord or target wins.
            if effective
                .actions
                .iter()
                .all(|other| other.target != bound.target)
            {
                let _ = effective.set_action(bound.chord, bound.target, bound.label);
            }
        }
        for bound in loaded.commands {
            // The same rule as a live edit: a moved command never takes a desktop chord or one
            // that runs an action, and the first of an app's commands on a chord keeps it.
            let _ = effective.set_command(&bound.app, &bound.action, bound.chord);
        }
        effective
    }
    pub fn save(&self) -> std::io::Result<()> {
        super::update_section("shortcuts", self.section()?)
    }

    pub fn save_in(&self, source: &dyn crate::SettingsSource) -> std::io::Result<()> {
        source.update_section("shortcuts", self.section()?)
    }

    /// What a settings file keeps of the table: the bindings the person moved
    /// off their current default, and the chords that run published actions.
    /// Loading puts these over the defaults ([`Self::normalise`]), so a release
    /// that changes a default reaches everyone who did not pick another chord,
    /// and an untouched default is never pinned in a file.
    #[must_use]
    pub fn stored(&self) -> Self {
        let defaults = Self::default();
        Self {
            bindings: self
                .bindings
                .iter()
                .filter(|(action, chord)| defaults.bindings.get(*action) != Some(*chord))
                .map(|(action, chord)| (*action, chord.clone()))
                .collect(),
            actions: self.actions.clone(),
            commands: self.commands.clone(),
        }
    }

    pub fn section(&self) -> std::io::Result<serde_json::Map<String, serde_json::Value>> {
        let value = serde_json::to_value(self.stored()).map_err(std::io::Error::other)?;
        Ok(value.as_object().cloned().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(target_os = "linux")]
    fn process_start_identity_rejects_pid_reuse_shape() {
        let current = process_start_ticks(std::process::id())
            .expect("the current Linux process has /proc stat data");
        assert!(current > 0);
        let stale = DisplayHardwareSnapshot {
            generated_unix_ms: 0,
            backend: "test".into(),
            publisher_pid: std::process::id(),
            publisher_start_ticks: current.saturating_add(1),
            ..DisplayHardwareSnapshot::default()
        };
        assert_ne!(
            process_start_ticks(stale.publisher_pid),
            Some(stale.publisher_start_ticks)
        );
    }

    #[test]
    #[cfg(not(target_os = "linux"))]
    fn unavailable_linux_process_identity_is_not_invented() {
        assert_eq!(process_start_ticks(std::process::id()), None);
    }

    tilo_test_env::scenario! {
        fn a_publisher_is_live_only_while_it_holds_its_lease;

        phase publisher_liveness_is_its_held_lease_not_its_proc_entry;
        {
            let dir = crate::test_dir();
            let (pid, start_ticks) = (4_000_000, 7);
            let lease_path = publisher_lease_path(dir.path(), pid, start_ticks);
            assert!(
                !publisher_live_in(dir.path(), pid, start_ticks),
                "no lease yet"
            );
            let lease = std::fs::File::create(&lease_path).unwrap();
            assert!(
                !publisher_live_in(dir.path(), pid, start_ticks),
                "a lease file its publisher no longer locks is a dead publisher's"
            );
            let lease = advisory_lock::FileLock::try_exclusive(lease).unwrap();
            assert!(publisher_live_in(dir.path(), pid, start_ticks));
            assert!(!publisher_live_in(dir.path(), pid, start_ticks + 1));
            assert!(!publisher_live_in(dir.path(), 0, start_ticks));
            drop(lease);
            assert!(
                !publisher_live_in(dir.path(), pid, start_ticks),
                "the kernel drops the lease with its holder"
            );

            let (own_pid, own_ticks) = publisher_identity_in(dir.path()).unwrap();
            assert_eq!(own_pid, std::process::id());
            assert!(publisher_live_in(dir.path(), own_pid, own_ticks));
            assert_eq!(
                publisher_identity_in(dir.path()).unwrap(),
                (own_pid, own_ticks),
                "publishing again keeps the one lease"
            );
        }

        phase input_snapshot_is_trusted_only_from_its_live_publisher;
        {
            let dir = std::env::temp_dir().join(format!("tilo-input-state-{}", std::process::id()));
            let path = dir.join("input-state.json");
            let pen = InputDeviceSnapshot {
                key: input_device_key(0x056a, 0x0374, "Wacom Intuos S Pen"),
                name: "Wacom Intuos S Pen".into(),
                kind: InputDeviceKind::Tablet,
                ..InputDeviceSnapshot::default()
            };
            assert_eq!(pen.key, "056a:0374:Wacom Intuos S Pen");
            let (publisher_pid, publisher_start_ticks) =
                publisher_identity_in(&dir).expect("hold a publisher lease");
            let live = InputHardwareSnapshot {
                publisher_pid,
                publisher_start_ticks,
                devices: vec![pen.clone(), pen],
                active_keyboard: None,
            };
            live.save_at(&path).unwrap();
            let back = InputHardwareSnapshot::load_at(&path).expect("live publisher");
            assert!(back.has(InputDeviceKind::Tablet));
            assert!(!back.has(InputDeviceKind::Touchpad));
            assert_eq!(
                back.of_kind(InputDeviceKind::Tablet).len(),
                1,
                "one section per identity, however many handles libinput opened"
            );

            let stale = InputHardwareSnapshot {
                publisher_start_ticks: live.publisher_start_ticks.wrapping_add(1),
                ..live
            };
            stale.save_at(&path).unwrap();
            assert!(
                InputHardwareSnapshot::load_at(&path).is_none(),
                "a reused PID must not resurrect a dead compositor's devices"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    tilo_test_env::scenario! {
        #[allow(
            clippy::float_cmp,
            reason = "presets are exact constants handed back unchanged"
        )]
        fn tablet_settings_keep_each_devices_choices;

        phase tablet_settings_round_trip_per_device_and_survive_a_bad_neighbour;
        {
            let mut pen = TabletConfig {
                output: Some("DP-2".into()),
                keep_aspect: true,
                left_handed: true,
                pressure_curve: pressure_curve_for_feel(0.0),
                lower_button: StylusButtonAction::Right,
                upper_button: StylusButtonAction::Shortcut(ShortcutAction::Search),
                ..TabletConfig::default()
            };
            pen.pad_buttons.insert(3, ShortcutAction::WorkspaceOverview);
            pen.pad_map_button = Some(1);
            let key = input_device_key(0x056a, 0x0374, "Wacom Intuos S Pen");
            let section = serde_json::json!({
                TABLETS_KEY: {
                    key.clone(): serde_json::to_value(&pen).unwrap(),
                    "0000:0000:Broken": {"keep_aspect": "sometimes"},
                }
            })
            .as_object()
            .unwrap()
            .clone();
            let tablets = tablets_from_section(&section);
            assert_eq!(tablets.get(&key), Some(&pen));
            assert_eq!(tablets.len(), 1, "a malformed entry is skipped, not fatal");

            let rich = RichInputConfig::from_section(&section);
            assert_eq!(rich.tablets.get(&key), Some(&pen));

            let fresh = TabletConfig::default();
            assert_eq!(fresh.output, None, "a new tablet spans the whole desktop");
            assert_eq!(fresh.pressure_curve, [0.0, 0.0, 1.0, 1.0]);
        }

        phase tip_feel_positions_and_curves_map_both_ways;
        {
            assert_eq!(pressure_curve_for_feel(0.5), PRESSURE_CURVE_PRESETS[3]);
            assert_eq!(pressure_curve_for_feel(0.0), PRESSURE_CURVE_PRESETS[0]);
            assert_eq!(pressure_curve_for_feel(1.0), PRESSURE_CURVE_PRESETS[6]);
            assert_eq!(pressure_curve_for_feel(f64::NAN), PRESSURE_CURVE_PRESETS[3]);
            assert_eq!(
                pressure_curve_for_feel(feel_for_pressure_curve(PRESSURE_CURVE_PRESETS[2])),
                PRESSURE_CURVE_PRESETS[2],
                "a preset reads back as itself"
            );
            assert!(
                (feel_for_pressure_curve([0.02, 0.73, 0.26, 0.98]) - 0.0).abs() < f64::EPSILON,
                "a hand-edited curve reads as its nearest preset"
            );
        }

        phase pad_dials_keep_a_choice_per_mode_and_the_eraser_its_own;
        {
            let mut pad = TabletConfig::default();
            assert_eq!(
                pad.dial_action(PadDial::Ring(0), 0),
                PadDialAction::Scroll,
                "an untouched ring scrolls"
            );
            pad.set_dial_action(PadDial::Ring(0), 2, PadDialAction::BrushSize);
            pad.set_dial_action(PadDial::Strip(1), 0, PadDialAction::Volume);
            assert_eq!(
                pad.dial_action(PadDial::Ring(0), 2),
                PadDialAction::BrushSize
            );
            assert_eq!(pad.dial_action(PadDial::Ring(0), 1), PadDialAction::Scroll);
            assert_eq!(pad.dial_action(PadDial::Strip(1), 0), PadDialAction::Volume);
            assert_eq!(
                pad.dial_action(PadDial::Strip(0), 0),
                PadDialAction::Scroll,
                "rings and strips are numbered apart"
            );

            let value = serde_json::to_value(&pad).unwrap();
            let back: TabletConfig = serde_json::from_value(value).unwrap();
            assert_eq!(back, pad);

            pad.set_dial_action(PadDial::Ring(0), 2, PadDialAction::Scroll);
            assert!(
                pad.pad_rings.is_empty(),
                "a ring back on its defaults stores nothing"
            );

        }
    }

    tilo_test_env::scenario! {
        fn input_settings_migrate_and_the_persons_layouts_and_engines_map_to_xkb;

        phase a_lone_layout_migrates_to_a_list_and_damage_falls_back_to_the_machine;
        {
            let section = serde_json::json!({ "keyboard_layout": "de" })
                .as_object()
                .unwrap()
                .clone();
            let cfg = RichInputConfig::from_section(&section);
            assert_eq!(cfg.keyboard_layout, "de");
            assert_eq!(cfg.keyboard_layouts, ["de"]);
            assert_eq!(cfg.active_source_index(), 0);

            let machine = || vec!["de".to_string(), "us".to_string()];
            let unset = RichInputConfig::from_section_or(&serde_json::Map::new(), &machine);
            assert_eq!(unset.keyboard_layouts, ["de", "us"]);
            let chosen = serde_json::json!({ "keyboard_layout": "fr" })
                .as_object()
                .unwrap()
                .clone();
            let chosen = RichInputConfig::from_section_or(&chosen, &|| {
                panic!("a chosen layout never asks the machine")
            });
            assert_eq!(chosen.keyboard_layouts, ["fr"]);
            let bare = RichInputConfig::from_section_or(&serde_json::Map::new(), &Vec::new);
            assert_eq!(bare.keyboard_layouts, ["us"], "no layout anywhere: US");
            let damaged = serde_json::json!({ "keyboard_layout": "../evil" })
                .as_object()
                .unwrap()
                .clone();
            let damaged = RichInputConfig::from_section_or(&damaged, &machine);
            assert_eq!(damaged.keyboard_layouts, ["de"]);
            assert_eq!(damaged.keyboard_layout, "de");

            let empty = RichInputConfig::from_section(&serde_json::Map::new());
            assert!(empty.touchpad_natural_scroll);
            assert!(!empty.mouse_natural_scroll);
        }

        phase four_xkb_groups_dedupe_and_engines_do_not_count_against_them;
        {
            let section = serde_json::json!({
                "keyboard_layout": "ime/rime",
                "keyboard_layouts": [
                    "us", "ime/rime", "de", "ime/rime", "ime/mozc", "fr", "es", "gb", "ime/anthy"
                ]
            })
            .as_object()
            .unwrap()
            .clone();
            let cfg = RichInputConfig::from_section(&section);
            assert_eq!(
                cfg.keyboard_layouts,
                ["us", "ime/rime", "de", "fr", "es", "ime/anthy"],
                "engines do not count against the four XKB groups; unknown engines are dropped"
            );
            assert_eq!(
                cfg.sources()
                    .iter()
                    .map(|s| s.id.as_str())
                    .collect::<Vec<_>>(),
                ["us", "de", "fr", "es"]
            );
            assert_eq!(cfg.active_source_index(), 1);
            assert_eq!(cfg.active_input_method(), Some(InputMethodEngine::Rime));
            assert_eq!(
                cfg.active_layout_index(),
                0,
                "an engine types on the primary layout"
            );
            assert!(cfg.xkb_options().is_empty());

            let capped = serde_json::json!({
                "keyboard_layout": "de:nodeadkeys",
                "keyboard_layouts": ["us", "de:nodeadkeys", "us", "../evil", "fr", "es", "gb"]
            })
            .as_object()
            .unwrap()
            .clone();
            let capped = RichInputConfig::from_section(&capped);
            assert_eq!(capped.keyboard_layouts.len(), MAX_KEYBOARD_INPUT_SOURCES);
            assert_eq!(capped.keyboard_layouts, ["us", "de:nodeadkeys", "fr", "es"]);
            assert_eq!(capped.active_source_index(), 1);
            assert_eq!(capped.sources()[1].variant.as_deref(), Some("nodeadkeys"));

            let mut interleaved = RichInputConfig {
                keyboard_layout: "de".into(),
                keyboard_layouts: vec!["us".into(), "ime/hangul".into(), "de".into()],
                ..Default::default()
            };
            interleaved.normalise_sources();
            assert_eq!(interleaved.active_source_index(), 2);
            assert_eq!(interleaved.active_layout_index(), 1);
            assert_eq!(interleaved.active_input_method(), None);

            let mut engine_only = RichInputConfig {
                keyboard_layout: "ime/anthy".into(),
                keyboard_layouts: vec!["ime/anthy".into()],
                ..Default::default()
            };
            engine_only.normalise_sources();
            assert_eq!(engine_only.keyboard_layouts, ["us", "ime/anthy"]);
            assert!(engine_only.xkb_options().is_empty(), "one layout needs no group toggle");
        }

        phase the_next_source_wraps_and_adding_a_source_is_bounded;
        {
            let mut cfg = RichInputConfig {
                keyboard_layout: "de".into(),
                keyboard_layouts: vec!["us".into(), "de".into(), "fr".into()],
                ..Default::default()
            };
            assert_eq!(cfg.select_next_source(), Some(2));
            assert_eq!(cfg.keyboard_layout, "fr");
            assert_eq!(cfg.select_next_source(), Some(0));
            assert_eq!(cfg.keyboard_layout, "us");
            let mut single = RichInputConfig::default();
            assert_eq!(single.select_next_source(), None);
            assert_eq!(single.keyboard_layout, "us");
            let mut with_engine = RichInputConfig {
                keyboard_layout: "us".into(),
                keyboard_layouts: vec!["us".into(), "ime/rime".into()],
                ..Default::default()
            };
            assert_eq!(with_engine.select_next_source(), Some(1));
            assert_eq!(
                with_engine.active_input_method(),
                Some(InputMethodEngine::Rime)
            );

            let mut four = RichInputConfig {
                keyboard_layouts: vec!["us".into(), "de".into(), "fr".into(), "es".into()],
                ..Default::default()
            };
            four.normalise_sources();
            assert!(!four.can_add_source("gb"));
            assert!(four.can_add_source("ime/rime"));
            assert!(!four.can_add_source("de"), "already present");
            assert!(!four.can_add_source("ime/nope"));
        }

        phase caps_lock_remaps_map_to_xkb_options_and_compose_wins;
        {
            for (choice, option) in [("ctrl", "ctrl:nocaps"), ("escape", "caps:escape")] {
                let section = serde_json::json!({ "caps_lock": choice })
                    .as_object()
                    .unwrap()
                    .clone();
                assert_eq!(
                    RichInputConfig::from_section(&section).xkb_options(),
                    [option]
                );
            }
            let composing = RichInputConfig {
                caps_lock: Some("escape".into()),
                compose_key: Some("caps".into()),
                ..Default::default()
            };
            assert_eq!(
                composing.xkb_options(),
                ["compose:caps"],
                "Caps Lock cannot be both Compose and Escape"
            );
            let mut toggling = RichInputConfig {
                keyboard_layouts: vec!["us".into(), "de".into()],
                compose_key: Some("ralt".into()),
                ..Default::default()
            };
            toggling.normalise_sources();
            assert_eq!(
                toggling.xkb_options(),
                ["compose:ralt"],
                "no XKB group toggle: it collides with Alt+Shift+Tab and switches silently"
            );
            assert!(RichInputConfig::default().xkb_options().is_empty());
        }

        phase an_engine_id_never_parses_as_an_xkb_layout;
        {
            assert!(KeyboardInputSource::parse("ime/rime").is_none());
            assert_eq!(
                InputSource::parse("ime/hangul"),
                Some(InputSource::InputMethod(InputMethodEngine::Hangul))
            );
            assert!(InputSource::parse("ime/../rime").is_none());
            for engine in [InputMethodEngine::Rime, InputMethodEngine::Hangul] {
                assert_eq!(
                    InputMethodEngine::from_source_id(&engine.source_id()),
                    Some(engine)
                );
            }
        }

        phase touchpad_and_pointer_choices_round_trip_and_bad_ones_reset_themselves;
        {
            let config = RichInputConfig {
                touchpad_click_method: TouchpadClickMethod::Clickfinger,
                touchpad_scroll_method: TouchpadScrollMethod::Edge,
                scroll_speed: 2.0,
                ..Default::default()
            };
            let section = serde_json::to_value(&config)
                .unwrap()
                .as_object()
                .unwrap()
                .clone();
            let back = RichInputConfig::from_section(&section);
            assert_eq!(back.touchpad_click_method, TouchpadClickMethod::Clickfinger);
            assert_eq!(back.touchpad_scroll_method, TouchpadScrollMethod::Edge);
            assert!((back.scroll_speed - 2.0).abs() < f64::EPSILON);

            let damaged = serde_json::json!({
                "touchpad_click_method": "three_finger_magic",
                "touchpad_scroll_method": "sideways",
                "scroll_speed": 99.0,
                "tap_to_click": false
            })
            .as_object()
            .unwrap()
            .clone();
            let cfg = RichInputConfig::from_section(&damaged);
            assert_eq!(cfg.touchpad_click_method, TouchpadClickMethod::Default);
            assert_eq!(cfg.touchpad_scroll_method, TouchpadScrollMethod::TwoFinger);
            assert!((cfg.scroll_speed - SCROLL_SPEED_MAX).abs() < f64::EPSILON);
            assert!(!cfg.tap_to_click, "the rest of the section survives");

            assert!((scroll_speed_from_slider(0.5) - 1.0).abs() < 1e-12);
            assert!((scroll_speed_from_slider(0.0) - SCROLL_SPEED_MIN).abs() < 1e-12);
            assert!((scroll_speed_from_slider(1.0) - SCROLL_SPEED_MAX).abs() < 1e-12);
            for position in [0.0, 0.25, 0.8] {
                let back = scroll_speed_to_slider(scroll_speed_from_slider(position));
                assert!((back - position).abs() < 1e-9, "{position} -> {back}");
            }
            assert!((clamp_scroll_speed(f64::NAN) - 1.0).abs() < f64::EPSILON);
        }
    }

    fn vkms_mode(width: u32, height: u32, refresh_mhz: u32) -> OutputMode {
        OutputMode {
            width,
            height,
            refresh_mhz,
        }
    }

    fn vkms_output(label: &str) -> DisplayOutputSnapshot {
        let modes = vec![
            vkms_mode(1024, 768, 60_004),
            vkms_mode(2560, 1600, 59_972),
            vkms_mode(2560, 1600, 59_987),
            vkms_mode(1920, 1080, 60_000),
            vkms_mode(800, 600, 60_317),
        ];
        DisplayOutputSnapshot {
            descriptor: OutputDescriptor {
                connector: label.into(),
                connector_label: label.into(),
                modes,
                hdr: false,
                vrr: false,
                color_profiles: vec![],
                monitor: None,
            },
            current_mode: vkms_mode(1024, 768, 60_004),
            scale: 1.0,
            builtin: false,
            sink_hdr: false,
            hdr_unavailable_reason: None,
            sink_vrr: false,
            vrr_unavailable_reason: None,
            unavailable_reason: None,
            color_profile_labels: BTreeMap::new(),
        }
    }

    tilo_test_env::scenario! {
        fn outputs_are_planned_onto_the_connectors_there_are;

        phase outputs_line_up_left_to_right_in_logical_pixels;
        {
            // Published out of order: connectors still map to specs by number.
            let outputs = [vkms_output("Virtual-2"), vkms_output("Virtual-1")];
            let config = plan_layout(&outputs, &[(2560, 1600, 2.0), (1920, 1080, 1.0)]).unwrap();
            let first = &config.outputs["Virtual-1"];
            let second = &config.outputs["Virtual-2"];
            assert_eq!(first.mode, Some(vkms_mode(2560, 1600, 59_987)));
            assert!((first.scale - 2.0).abs() < f64::EPSILON);
            assert!(first.primary && !second.primary);
            assert_eq!((first.x, second.x), (0, 1280));
            assert_eq!(second.mode, Some(vkms_mode(1920, 1080, 60_000)));
            assert_eq!(
                logical_extent((2560, 1600), 2.0, OutputTransform::Normal),
                (1280, 800)
            );
        }

        phase a_missing_mode_lists_the_ones_there_are;
        {
            let error = plan_layout(&[vkms_output("Virtual-1")], &[(1366, 768, 1.0)]).unwrap_err();
            assert!(error.contains("Virtual-1 offers no 1366x768"), "{error}");
            assert!(error.contains("2560x1600, 1920x1080"), "{error}");
        }

        phase a_count_mismatch_is_refused;
        {
            let error =
                plan_layout(&[vkms_output("Virtual-1")], &[(800, 600, 1.0), (800, 600, 1.0)])
                    .unwrap_err();
            assert!(error.contains("shows 1 output"), "{error}");
        }

        phase connectors_sort_by_number;
        {
            let mut labels = ["Virtual-10", "Virtual-2", "Virtual-1"];
            labels.sort_by_key(|label| connector_order(label));
            assert_eq!(labels, ["Virtual-1", "Virtual-2", "Virtual-10"]);
        }
    }
}
