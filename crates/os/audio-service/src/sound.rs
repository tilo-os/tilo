//! The `sound` resource: where sound plays and records, how loud, and the
//! actions that change it, for quick settings, Settings, media keys, a
//! script and an agent alike.
//!
//! Each output and input is a child offering to play (or record) through
//! it. Choosing one makes it the default and releases every stream to
//! follow the default, never pinning a stream to the device: a pinned
//! stream stays put when a headset is plugged in later, and `WirePlumber`
//! remembers the pin for the app's next stream.
//!
//! The graph is read with `pw-dump` and changed with `wpctl`, on the
//! service's worker; the reading follows after every change and whenever
//! the policy reports a device arriving or leaving ([`SoundService::refresh`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tilo_actions::ResourceSpec;
use tilo_resource::Effect;
use tilo_service::{offer, unavailable};

/// The resource's id.
pub const SOUND: &str = "sound";

/// What every output's resource id starts with.
const OUTPUT: &str = "sound-output:";

/// The id of the resource that stands for the output at `node`.
#[must_use]
pub fn output_id(node: u32) -> String {
    format!("{OUTPUT}{node}")
}

/// The audio node the resource id `id` names, if it names an output.
#[must_use]
pub fn output_node(id: &str) -> Option<u32> {
    id.strip_prefix(OUTPUT)?.parse().ok()
}

/// How far a step of the volume moves it.
pub const VOLUME_STEP: f32 = 0.05;

/// The volume a step from `volume` lands on, up or down: what the volume keys and their actions
/// set, and what a readout of them shows before the sound answers.
#[must_use]
pub fn stepped_volume(volume: Option<f32>, up: bool) -> f32 {
    let step = if up { VOLUME_STEP } else { -VOLUME_STEP };
    (volume.unwrap_or(0.0) + step).clamp(0.0, 1.0)
}

/// Where the sound can go, as what plays names it: one destination per
/// output, the one playing marked.
#[must_use]
pub fn destinations(sound: &Sound) -> Vec<super::media::Output> {
    sound
        .outputs
        .iter()
        .map(|device| super::media::Output {
            token: output_id(device.node),
            label: device.label.clone(),
            current: device.chosen,
        })
        .collect()
}

/// What the `sound` resource reads.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent fact of the device's sound, read as it is by Settings and the bar"
)]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
#[serde(default, rename_all = "kebab-case")]
pub struct Sound {
    /// The output sound plays through, by node id.
    pub output: Option<u32>,
    /// Its level from 0 to 1, whether or not muted.
    pub volume: Option<f32>,
    pub muted: bool,
    /// The input sound records from, by node id.
    pub input: Option<u32>,
    /// Its level from 0 to 1, whether or not muted.
    pub input_volume: Option<f32>,
    pub input_muted: bool,
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    /// Every application's stream, playing or recording.
    pub streams: Vec<Stream>,
    /// The applications using the camera or the microphone right now, named
    /// as the bar names them.
    pub uses: Vec<Use>,
    /// The sound cards, and the profiles each offers.
    pub hardware: Vec<Card>,
    /// The sound themes installed here, which system sounds are looked up
    /// in. The person chooses one in Settings by the name it is shown by; a
    /// theme a machine does not have is not offered.
    pub themes: Vec<SoundTheme>,
    /// A stereo output here can play as one mix: the sound service mixes it
    /// down. Settings shows its mono control where this is true.
    pub mono_output: bool,
    /// The device can record a microphone with echo cancellation: the
    /// cancelling config is installed and a microphone is there.
    pub echo_cancellation: bool,
    /// Actions taken and not yet answered by the device, by id.
    pub pending: Vec<String>,
    /// Why the last change did not happen, until the next one.
    pub problem: Option<String>,
}

/// One output or input.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
#[serde(default, rename_all = "kebab-case")]
pub struct Device {
    /// Its `PipeWire` node id.
    pub node: u32,
    /// Its `node.name`, the machine name a tone or a meter captures on.
    pub name: String,
    pub label: String,
    /// The one in use.
    pub chosen: bool,
    pub volume: Option<f32>,
    pub muted: bool,
    /// The channels it plays or records: a stereo output takes a balance,
    /// a mono one no speaker test.
    pub channels: usize,
    /// The Bluetooth codec it is on, when it advertises one.
    pub codec: Option<String>,
    /// What kind of thing it is, as the device reports it (`device.form-factor`):
    /// speakers, headphones or a headset.
    pub form_factor: Option<String>,
}

/// What an application is using the camera or the microphone for.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum UseKind {
    #[default]
    Microphone,
    Camera,
}

/// One application using the camera or the microphone right now: the stream
/// `PipeWire` names, the process and executable behind it, what the bar
/// calls the application, and what it uses.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
#[serde(default, rename_all = "kebab-case")]
pub struct Use {
    /// The `PipeWire` client id.
    pub client_id: u32,
    /// The process `PipeWire`'s server attests behind the client.
    pub pid: u32,
    /// The application's id, from its executable's desktop entry.
    pub app_id: String,
    /// The application, as its executable names it.
    pub label: String,
    /// The executable behind it.
    pub binary: String,
    pub kind: UseKind,
}

/// One application's stream: what it plays or records, how loud, and where.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
#[serde(default, rename_all = "kebab-case")]
pub struct Stream {
    /// Its `PipeWire` node id.
    pub node: u32,
    /// The application, as it named itself.
    pub application: String,
    /// What it plays, when the application says.
    pub media: Option<String>,
    /// Whether it plays (`true`) or records.
    pub playback: bool,
    /// The output (or input) it is linked to now.
    pub target: Option<u32>,
    pub volume: Option<f32>,
    pub muted: bool,
}

impl Stream {
    /// What a page calls the stream: the application that owns it.
    #[must_use]
    pub fn label(&self) -> String {
        self.application.clone()
    }

    /// What it plays or records, when the application says: a page shows it
    /// beside the application, as its own fact.
    #[must_use]
    pub fn plays(&self) -> Option<&str> {
        self.media.as_deref().filter(|media| !media.is_empty())
    }
}

/// One sound card (a codec or a Bluetooth transport) and its profiles.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
#[serde(default, rename_all = "kebab-case")]
pub struct Card {
    /// Its `PipeWire` device id, the handle a profile is chosen by.
    pub node: u32,
    pub label: String,
    /// The index of the profile in use.
    pub profile: Option<u32>,
    pub profiles: Vec<Profile>,
}

/// One profile a sound card offers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
#[serde(default, rename_all = "kebab-case")]
pub struct Profile {
    pub index: u32,
    pub label: String,
    /// Whether the card offers it here and now.
    pub available: bool,
}

/// One sound theme installed here: what system sounds are looked up in.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
#[serde(default, rename_all = "kebab-case")]
pub struct SoundTheme {
    /// The theme's directory name, which a preference names it by.
    pub id: String,
    /// Its name as its own index gives it, for a person to read.
    pub name: String,
}

/// The `sound` resource, as a declared type: the outputs, the inputs and the
/// card's controls.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.audio.sound", label = "Sound")]
pub struct SoundReading;

/// One sound output, as a declared type: playing through it is
/// [`SoundAction::RouteOutput`]'s.
#[derive(tilo_resource::Row)]
#[row(
    kind = "so.tilo.audio.output",
    label = "Sound output",
    effects = SoundAction
)]
pub struct OutputRow;

/// One sound input, as a declared type: recording from it is
/// [`SoundAction::SelectInput`]'s.
#[derive(tilo_resource::Row)]
#[row(
    kind = "so.tilo.audio.input",
    label = "Sound input",
    effects = SoundAction
)]
pub struct InputRow;

/// Which ear a test tone plays in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestSide {
    Both,
    Left,
    Right,
}

impl TestSide {
    /// The side the action's `channel` argument names: nothing (or `both`)
    /// plays both, `left` and `right` one of them.
    ///
    /// # Errors
    /// The argument names no side.
    pub fn of(channel: Option<&str>) -> Result<Self, String> {
        match channel.map(str::trim) {
            None | Some("" | "both") => Ok(Self::Both),
            Some("left") => Ok(Self::Left),
            Some("right") => Ok(Self::Right),
            Some(other) => Err(format!(
                "a test tone plays left, right or both, not {other}"
            )),
        }
    }

    /// The ear as the audio runtime names it: `None` both.
    #[must_use]
    pub const fn left(self) -> Option<bool> {
        match self {
            Self::Both => None,
            Self::Left => Some(true),
            Self::Right => Some(false),
        }
    }
}

/// The `sound` resource's actions; each changes this device only.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.audio.sound")]
pub enum SoundAction {
    /// Set the volume.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        idempotent,
        icon = "volume-2",
        keywords = "sound, loudness, audio level, speaker, lautstärke"
    )]
    SetVolume {
        #[param("Volume from 0 to 1")]
        level: f64,
    },
    /// Turn the volume up by a step.
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "volume-2", keywords = "louder, volume up, lauter")]
    VolumeUp,
    /// Turn the volume down by a step.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        icon = "volume-1",
        keywords = "quieter, volume down, leiser"
    )]
    VolumeDown,
    /// Mute or unmute the sound.
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent, icon = "volume-x", keywords = "sound, silence")]
    SetMuted {
        #[param("Whether the sound is muted")]
        muted: bool,
    },
    /// Unmute the sound when it is muted, and mute it when it is not.
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "volume-x", keywords = "mute, unmute, stumm")]
    ToggleMuted,
    /// Play sound through an output.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        row,
        idempotent,
        icon = "speaker",
        on = OutputRow,
        keywords = "speakers, headphones"
    )]
    RouteOutput {
        #[param("The output's audio node")]
        node: u32,
    },
    /// Record sound from an input.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        row,
        idempotent,
        icon = "mic",
        on = InputRow,
        keywords = "microphone, input"
    )]
    SelectInput {
        #[param("The input's audio node")]
        node: u32,
    },
    /// Mute or unmute the microphone.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        idempotent,
        icon = "mic-off",
        keywords = "microphone, mic mute"
    )]
    SetInputMuted {
        #[param("Whether the microphone is muted")]
        muted: bool,
    },
    /// Unmute the microphone when it is muted, and mute it when it is not.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        icon = "mic-off",
        keywords = "microphone, mic mute, mikrofon"
    )]
    ToggleInputMuted,
    /// Set the microphone's level.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        idempotent,
        icon = "mic",
        keywords = "microphone level, mic gain, eingangspegel"
    )]
    SetInputVolume {
        #[param("Level from 0 to 1")]
        level: f64,
    },
    /// Play (or record) one application's stream through an output (or
    /// input), or release it to follow the default.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        idempotent,
        icon = "speaker",
        keywords = "per-app volume, application routing, app stream"
    )]
    RouteStream {
        #[param("The stream's audio node")]
        stream: u32,
        #[param("The output's (or input's) audio node; none follows the default")]
        device: Option<u32>,
    },
    /// Set one application's volume.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        idempotent,
        icon = "volume-2",
        keywords = "per-app volume, application level, app stream"
    )]
    SetStreamVolume {
        #[param("The stream's audio node")]
        stream: u32,
        #[param("Level from 0 to 1")]
        level: f64,
    },
    /// Mute or unmute one application.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        idempotent,
        icon = "volume-x",
        keywords = "per-app mute, application mute, app stream"
    )]
    SetStreamMuted {
        #[param("The stream's audio node")]
        stream: u32,
        #[param("Whether the stream is muted")]
        muted: bool,
    },
    /// Use another profile of a sound card (high fidelity, a headset's
    /// microphone).
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        idempotent,
        icon = "speaker",
        keywords = "profile, hfp, a2dp, high fidelity, headset"
    )]
    SetProfile {
        #[param("The sound card's device id")]
        device: u32,
        #[param("The profile's index")]
        profile: u32,
    },
    /// Play a short, quiet tone through an output and nowhere else, so a
    /// person can tell which device it is: both ears, or one of them. It
    /// stops by itself and changes nothing else about the sound.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        icon = "volume-2",
        on = OutputRow,
        keywords = "test sound, identify, which speaker, left, right"
    )]
    TestOutput {
        #[param("The output's audio node")]
        node: u32,
        #[param("The ear it plays in: left or right; none plays both")]
        channel: Option<String>,
    },
}

/// The sound resource as a view of another language reads and changes it: its reading
/// ([`Sound`]) as its fields and its actions ([`SoundAction`]) as its verbs.
#[must_use]
pub fn surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Sound, SoundAction>("sound", "Sound")
}

/// The sound resource reading `sound`.
#[must_use]
pub fn resource(sound: &Sound) -> ResourceSpec {
    let mut resource = offer::<SoundAction>(tilo_resource::typed_resource::<SoundReading>(
        SOUND,
        crate::i18n::name("so.tilo.audio.sound", "Sound"),
    ));
    if sound.output.is_none() {
        for action in [
            "set-volume",
            "volume-up",
            "volume-down",
            "set-muted",
            "toggle-muted",
        ] {
            unavailable(
                &mut resource,
                action,
                "no_output",
                "There is no sound output",
            );
        }
    }
    if sound.input.is_none() {
        for action in ["set-input-muted", "toggle-input-muted", "set-input-volume"] {
            unavailable(&mut resource, action, "no_input", "There is no sound input");
        }
    }
    if sound.streams.is_empty() {
        for action in ["route-stream", "set-stream-volume", "set-stream-muted"] {
            unavailable(
                &mut resource,
                action,
                "no_streams",
                "No application is playing or recording",
            );
        }
    }
    if !sound
        .hardware
        .iter()
        .any(|card| card.profiles.iter().any(|profile| profile.available))
    {
        unavailable(
            &mut resource,
            "set-profile",
            "no_profiles",
            "No sound card offers a profile",
        );
    }
    let outputs = sound.outputs.iter().map(|device| {
        let bindings = tilo_resource::RowBindings::new()
            .bind(
                SoundAction::ROUTE_OUTPUT,
                [("node", u64::from(device.node).into())],
            )
            .bind(
                SoundAction::TEST_OUTPUT,
                [("node", u64::from(device.node).into())],
            );
        tilo_resource::LiveRow::typed_with::<OutputRow>(
            output_id(device.node),
            device.label.clone(),
            &bindings,
        )
        .into_resource()
    });
    let inputs = sound.inputs.iter().map(|device| {
        let bindings = tilo_resource::RowBindings::new().bind(
            SoundAction::SELECT_INPUT,
            [("node", u64::from(device.node).into())],
        );
        tilo_resource::LiveRow::typed_with::<InputRow>(
            format!("sound-input:{}", device.node),
            device.label.clone(),
            &bindings,
        )
        .into_resource()
    });
    resource.with_children(outputs.chain(inputs))
}

/// The specs a reading published as lines stands for: the session's side
/// of a `tilo-audio --serve` ([`tilo_service::lines::Remote`]).
#[must_use]
pub fn publish(readings: &BTreeMap<String, Value>) -> Vec<ResourceSpec> {
    let sound = readings
        .get(SOUND)
        .and_then(|value| serde_json::from_value::<Sound>(value.clone()).ok())
        .unwrap_or_default();
    vec![resource(&sound)]
}

#[cfg(feature = "service")]
mod service;
#[cfg(feature = "service")]
pub use service::{Graph, Read, SoundService, SystemGraph};
