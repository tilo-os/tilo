//! The person's other devices as the device publishes them: what each one is, what it can take
//! from this one, the sounds that travel between them, and the session one of them hands this one.

use tilo_resource::Effect;

/// What one of the person's devices can use of another, as a remote use names it.
pub const REMOTE_KINDS: [&str; 4] = ["camera", "microphone", "scanner", "controller"];

/// The reasons a key's access ends, as the record's revocations keep them.
pub const REASONS: [&str; 4] = ["retired", "lost", "stolen", "compromised"];

/// What the resource offers beside its reading: a press on one of its rows.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.session.devices")]
pub enum DevicesAction {
    /// Press one of the person's devices
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Press {
        /// The row's key, as the reading lists it.
        #[param("The row, as the reading lists it")]
        row: String,
        /// What was pressed on it: its body, the action it names, or its answer to a device asking
        /// for this one's sound.
        #[param("The part of the row that was pressed")]
        part: RowPart,
    },
    /// Move a paired Bluetooth accessory to another of the person's devices
    #[effect(kind = "outside")]
    #[effect(own_device)]
    HandOff {
        /// The accessory's address.
        #[param("The accessory's address")]
        address: String,
        /// The device that takes it, as the reading lists its id.
        #[param("The device to move it to")]
        device: String,
    },
    /// Make this device one of the person's, with the ticket another of their devices printed
    #[effect(kind = "outside")]
    #[effect(own_device)]
    LogIn {
        /// The ticket the person's other device printed.
        #[param("The ticket to log in with")]
        ticket: String,
    },
    /// Take back another of the person's devices: its login ends everywhere, and every host it
    /// reaches refuses it from then on
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Revoke {
        /// The device's key, in hex, as their keys record and every list of theirs names it
        #[param("The device's key, in hex, as their keys record names it")]
        device: String,
        /// Why its access ends: `lost`, `stolen`, `retired` or `compromised`; `retired` when none
        /// is given.
        #[param("Why its access ends: lost, stolen, retired or compromised", choices = REASONS)]
        reason: Option<String>,
    },
    /// Name one of the person's keys: what every list of them, on every device of theirs, reads it
    /// by from then on. Two computers set up the same way enrol under one name, so the person tells
    /// them apart here.
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Rename {
        /// The key, in hex, as their keys record names it
        #[param("The key, in hex, as their keys record names it")]
        device: String,
        /// The name it should read by
        #[param("The name it should read by")]
        name: String,
    },
    /// Run the person's work on one of their devices, or stop running it there
    ///
    /// Their shortcuts, their agents' turns and the work their other devices offload then wait for
    /// another device they allow.
    #[effect(kind = "outside")]
    #[effect(own_device)]
    RunWork {
        /// The device's key, in hex, as their record of their devices names it
        #[param("The device's key, in hex, as their record names it")]
        device: String,
        /// Whether their work runs there
        #[param("Whether your work runs on the device")]
        runs: bool,
    },
    /// Use another of the person's devices' connection here
    ///
    /// It asks its person, then shares its connection for a while over a hotspot this device
    /// joins.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        keywords = "tether, hotspot, mobile data, share connection"
    )]
    UseConnection {
        /// The device whose connection to use, as the reading lists its id.
        #[param("The device whose connection to use")]
        device: String,
    },
    /// Stop using another device's connection here, or stop sharing this one's
    #[effect(kind = "outside")]
    #[effect(own_device)]
    StopConnection,
    /// Use another of the person's devices' camera, microphone, scanner or game controller
    ///
    /// Its camera, microphone or scanner serves the app in front here; this device's game
    /// controller plays the app in front there. The device whose camera, microphone or scanner it is asks its person, naming the app; a
    /// controller's goes to the app the other device has in front, as its person says yes there.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        keywords = "remote camera, webcam, microphone, scanner, gamepad, game controller"
    )]
    UseRemote {
        /// The other device, as the reading lists its id.
        #[param("The other device")]
        device: String,
        /// What to use: `camera`, `microphone`, `scanner`, or `controller` to send this device's.
        #[param("What to use", choices = REMOTE_KINDS)]
        kind: String,
    },
    /// Stop using another device's camera, microphone, scanner or game controller
    #[effect(kind = "outside")]
    #[effect(own_device)]
    StopRemote {
        /// The use, as the reading lists it.
        #[param("The use, as the reading lists it")]
        id: String,
    },
    /// Start a new person on this device, when no person's certificate names it yet
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Found,
    /// Write a backup of this computer's identity, to carry it to another computer: the person
    /// seals it with a passphrase they choose, and the file goes where they choose
    #[effect(kind = "outside")]
    #[effect(own_device)]
    BackUpIdentity,
    /// Read the person's devices
    ///
    /// The reading every view of them shows — what each is, what it can take, and the sets they
    /// form — as an action a script or an agent reads too.
    #[effect(kind = "read")]
    Read,
}

/// The Devices section as a view of another language reads it (`device.devices`): the person's
/// devices, and what plays here that one of them can take. The section itself publishes the rows
/// the panel draws ([`DevicesReading`]); a view reads the devices it shows and presses the same
/// resource, so the two never say different things.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
pub struct DevicesView {
    pub devices: Vec<PersonalDeviceView>,
    /// Every key the person's root certified, as the record of their own workspace lists them:
    /// their computers, the agents' grants and their own scripts, with the ones the root took back.
    #[serde(default)]
    pub access: Vec<AccessKey>,
    /// What plays here, titled, while media continuity is on: what a press on another device
    /// sends.
    #[serde(default)]
    pub playing: Option<String>,
    /// The sound of this device's that a press on a device would send.
    #[serde(default)]
    pub chosen: Option<u64>,
    /// The sounds this device can send to another, as the remote audio service reads them.
    #[serde(default)]
    pub sounds: Vec<SendableSound>,
    /// The sounds on their way to or from another device.
    #[serde(default)]
    pub routes: Vec<SoundRoute>,
    /// The devices asking to play a sound of this one's.
    #[serde(default)]
    pub asks: Vec<SoundAsk>,
    /// Whether this device holds a person's certificate: logged in, with workspaces of theirs to
    /// show.
    #[serde(default)]
    pub signed_in: bool,
    /// The workspaces this device's shell lists, as the person reads them.
    #[serde(default)]
    pub workspaces: Vec<DeviceWorkspace>,
    /// The workspace this device's shell is in, by its key: the one the person last picked here,
    /// else their own. Empty before anyone signed in.
    #[serde(default)]
    pub workspace: String,
    /// Whether the person picked that workspace on this device since it started, rather than it
    /// being their own for want of a pick.
    #[serde(default)]
    pub picked: bool,
    /// Whether this device does not hold that workspace yet: its window waits for it.
    #[serde(default)]
    pub waiting: bool,
    /// Why that workspace's host did not let this device in, while it waits; empty when it
    /// did not refuse.
    #[serde(default)]
    pub held_back: String,
    /// What [`Self::held_back`] says in a few words, as its banner's title: the device keeping
    /// that workspace is away, or it refused; empty when it did not refuse.
    #[serde(default)]
    pub held_back_title: String,
    /// Why the last login or revocation failed, in the words of whoever refused it; empty when it
    /// did not.
    #[serde(default)]
    pub refused: String,
    /// The connection this device uses from another of the person's devices, or shares with one,
    /// while it does.
    #[serde(default)]
    pub connection: Option<ConnectionView>,
    /// The cameras, microphones, scanners and game controllers this device uses of another of
    /// the person's, or lends one, while it does.
    #[serde(default)]
    pub remote: Vec<RemoteUseView>,
    /// What this device is still waiting for from another of the person's devices: a list read
    /// from what has arrived is not whole until it has.
    #[serde(default)]
    pub arriving: Vec<StillArrivingFrom>,
}

/// One of the person's devices this device is still waiting on: for the keys their own records
/// open with, which it keeps what it writes of their own for, or for records it holds and cannot
/// open yet.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
pub struct StillArrivingFrom {
    /// The device, its key in lowercase hex.
    pub device: String,
    /// The device as the person named it.
    pub label: String,
    /// Whether this device waits on it for the keys of the person's own records.
    pub keys: bool,
    /// How many records this device waits on it for.
    pub records: i64,
}

/// A camera, microphone, scanner or game controller one of the person's devices uses of another.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
pub struct RemoteUseView {
    /// The use, which stopping it names.
    pub id: String,
    /// The other device, by its id.
    pub device: String,
    /// What the person calls it.
    pub label: String,
    /// `camera`, `microphone`, `scanner` or `controller`.
    pub kind: String,
    /// The app it is for: the one it is used in, or, for a controller, its name until it is
    /// granted.
    pub app: String,
    /// This device asked for it, rather than deciding.
    pub asking: bool,
    /// Its person said yes: it runs until `until_ms`.
    pub granted: bool,
    /// When it stops unless renewed, in Unix milliseconds; 0 while it waits for a yes.
    pub until_ms: i64,
}

/// A connection one of the person's devices shares with another for a while.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
pub struct ConnectionView {
    /// The other device, by its id.
    pub device: String,
    /// What the person calls it.
    pub label: String,
    /// This device shares its connection, rather than using the other's.
    pub sharing: bool,
    /// The hotspot it is shared over; empty while the sharing device's person was not asked yet.
    pub network: String,
    /// The device using it joined that hotspot.
    pub joined: bool,
    /// When the sharing stops, in Unix milliseconds.
    pub until_ms: i64,
}

/// One of the person's devices as a view of another language reads it.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "what the fabric says of this device now: independent facts"
)]
pub struct PersonalDeviceView {
    /// The fabric id, which names the device in the section's actions.
    pub id: String,
    pub label: String,
    /// It has a live session with this device now.
    pub online: bool,
    /// It is heard on this device's local network, so the two reach each other directly.
    pub nearby: bool,
    /// This machine.
    pub local: bool,
    /// It shows, so its display can be arranged beside this one's.
    pub display: bool,
    /// One of its interfaces wakes on a magic packet.
    pub wakeable: bool,
    /// It plays the sound this device sends it.
    pub audio_output: bool,
    /// The screens it drives, as the record of the person's devices says it: what a view arranges
    /// beside this device's own, and places by their shared ids.
    #[serde(default)]
    pub displays: Vec<DeviceDisplayView>,
    /// When a session of it was last with a host, in milliseconds since the Unix epoch; `0` when
    /// it never said.
    pub seen_ms: u64,
    /// What it last said it holds of each workspace it mounts, by what losing that device would
    /// cost: empty until it said.
    pub storage: Vec<tilo_system_resources::storage::WorkspaceHold>,
}

/// One screen a device drives, as the person's devices record keeps it: what the person placed
/// across their devices, and what a view draws on that arrangement.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
pub struct DeviceDisplayView {
    /// Its stable id, which the person's shared layout places it by.
    pub output: String,
    /// What a person knows it by.
    pub name: String,
    /// It is the device's own panel.
    pub builtin: bool,
    /// Where its top-left corner stands in the device's own layout.
    pub x: i32,
    pub y: i32,
    /// How much of the device's desktop it shows, in logical pixels.
    pub width: u32,
    pub height: u32,
    /// It is plugged in, and it shows something.
    pub connected: bool,
    pub enabled: bool,
}

/// One key that may act as the person, as the record of their own workspace keeps it: one of
/// their computers, an agent's grant, or a key they made for their own script or backend.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one fact the record states of a key, read apart by a view"
)]
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
pub struct AccessKey {
    /// Its key, in hex: what a rename or a revocation names it by.
    pub id: String,
    /// What a list of the person's keys calls it.
    pub label: String,
    /// What kind of key it is.
    pub kind: AccessKind,
    /// The agent a computer runs ("Claude Code"), as the sessions it opened said; empty for a
    /// computer no agent works on.
    pub agent: String,
    /// This machine.
    pub current: bool,
    /// The person's root took it back: every device of theirs refuses it from then on.
    pub revoked: bool,
    /// It has a live session with this device now.
    pub online: bool,
    /// It is heard on this device's local network, so the two reach each other directly.
    pub nearby: bool,
    /// Its first six bytes, which every list of the person's keys shows it by.
    pub fingerprint: String,
    /// When the person's root certified it, in Unix milliseconds.
    #[serde(default)]
    pub issued_ms: Option<i64>,
    /// When it stops being good, in Unix milliseconds; none while it lasts until it is revoked.
    #[serde(default)]
    pub expires_ms: Option<i64>,
    /// When a session of it was last with a host, in Unix milliseconds; none before it ever was.
    #[serde(default)]
    pub last_active_ms: Option<i64>,
    /// The one workspace an agent's grant reaches, by its id; empty for every workspace of the
    /// person's, and for a computer.
    #[serde(default)]
    pub workspace: String,
    /// The person runs their work here: their shortcuts, their agents' turns and the work their
    /// other devices offload. False when their record of their devices excluded this one.
    #[serde(default = "yes")]
    pub runs_work: bool,
    /// It offers the person's workspaces its compute: their shortcuts, their agents' turns and the
    /// work their other devices offload.
    #[serde(default)]
    pub offers_compute: bool,
    /// The workspaces it keeps, as it last said so.
    #[serde(default)]
    pub keeps: Vec<String>,
}

/// The default of a flag that reads as on until the record says otherwise.
const fn yes() -> bool {
    true
}

/// What a key that may act as the person is.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum AccessKind {
    /// One of their devices.
    #[default]
    Device,
    /// An agent's grant: a key an agent signs with for them.
    Agent,
    /// A key they made for their own script or backend.
    Script,
    /// A host they let run their workspace's computer: none of their devices, it certifies that
    /// computer for the workspace's records it names, until they remove it.
    Placing,
}

/// The Devices section as a view of another language reads it (`device.devices`).
#[must_use]
pub(crate) fn surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<DevicesView, DevicesAction>("devices", "Devices")
}

/// What was pressed on a row of the Devices section.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum RowPart {
    /// The row itself.
    Row,
    /// The one action the row names (stop, cancel, try again).
    Action,
    /// Allow, on a request.
    Allow,
    /// Decline, on a request.
    Decline,
    /// Drive the device with this machine's pointer.
    Control,
}

/// One sound of this device's that can be sent to another.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, tilo_resource::JsonSchema,
)]
pub struct SendableSound {
    /// Names the sound in the panel's effects, and follows it while the
    /// person can still pick it.
    pub token: u64,
    pub label: String,
    /// One application's sound, or everything this device plays.
    pub application: bool,
}

/// One route of a sound, on its way or playing.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, tilo_resource::JsonSchema,
)]
pub struct SoundRoute {
    /// Names the route in the panel's effects.
    pub id: String,
    /// The sound that travels, as the route names it.
    pub label: String,
    /// What the route is doing now, in words that name the other device.
    pub detail: String,
    /// The route stopped and is only shown until it is dismissed.
    pub stopped: bool,
}

/// Another of the person's devices asking to play a sound of this one's.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, tilo_resource::JsonSchema,
)]
pub struct SoundAsk {
    /// Names the ask in the panel's effects.
    pub id: String,
    /// The sound it would play here.
    pub media: String,
    /// The device asking, as the person knows it.
    pub source: String,
}

/// A workspace this device's shell lists, as a view of the devices reads it:
/// the same `key` and `name` the layout's workspaces go by.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
pub struct DeviceWorkspace {
    pub key: String,
    pub name: String,
}

/// One copy the desktop keeps, as the Clipboard section lists it: the row's
/// face without its bytes.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, tilo_resource::JsonSchema,
)]
pub struct ClipboardCopy {
    /// Names the copy in the panel's effects.
    pub key: String,
    /// The format its bytes are in.
    pub mime: String,
    /// Its first line, when it is text.
    pub text: Option<String>,
    /// When it was copied, in Unix milliseconds.
    pub created_ms: u64,
    /// Whether the person keeps it when the history is cleared.
    pub pinned: bool,
    /// The device another of the person's devices shared it from.
    pub from: Option<String>,
}
