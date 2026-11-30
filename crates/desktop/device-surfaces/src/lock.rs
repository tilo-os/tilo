//! The lock screen, as the session publishes it (`lock`): the time, whose session this is, what
//! the device says about itself, what plays, and the answer to the last password.
//!
//! The reading shows and the lock's view asks; neither decides. The password goes to the session
//! as it is typed ([`LockEffect::TypePassword`]), and [`LockEffect::Unlock`] asks the session to
//! check it: only the session's check lifts the lock, whatever the view shows.

use serde::{Deserialize, Serialize};
use tilo_resource::Effect;

/// What the lock screen asks of the session.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.lock.screen")]
pub enum LockEffect {
    /// Type the password
    #[effect(kind = "outside")]
    #[effect(own_device)]
    TypePassword {
        #[param(secret, "The password field's whole value")]
        password: String,
    },
    /// Unlock with the password typed
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Unlock,
    /// Switch to the next keyboard layout
    #[effect(kind = "outside")]
    #[effect(own_device, keywords = "keyboard, layout, language, input")]
    NextLayout,
    /// Play or pause what is playing
    #[effect(kind = "outside")]
    #[effect(own_device, keywords = "music, media, pause, resume")]
    PlayPause,
    /// Play the next song
    #[effect(kind = "outside")]
    #[effect(own_device, keywords = "music, media, skip")]
    NextTrack,
    /// Play the previous song
    #[effect(kind = "outside")]
    #[effect(own_device, keywords = "music, media, skip")]
    PreviousTrack,
    /// Suspend the computer
    #[effect(kind = "outside")]
    #[effect(
        label = "session-power-suspend",
        own_device,
        keywords = "sleep, standby"
    )]
    Suspend,
    /// Restart the computer
    #[effect(kind = "outside")]
    #[effect(
        label = "session-power-restart",
        own_device,
        destructive,
        keywords = "reboot, reset"
    )]
    Restart,
    /// Shut the computer down
    #[effect(kind = "outside")]
    #[effect(
        label = "session-power-shut-down",
        own_device,
        destructive,
        keywords = "shutdown, power off"
    )]
    ShutDown,
}

/// What plays, as the lock screen says it: the song and what the player in front can be asked to
/// do about it. A locked screen shows no more than that: no queue, no scrubber, no choice of
/// player.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is an independent capability the player reports"
)]
pub struct Media {
    /// The song's name.
    pub title: String,
    /// Who it is by.
    pub subtitle: String,
    /// Whether it plays now, which is what the middle control offers to change.
    pub playing: bool,
    /// Whether the player can be paused and resumed.
    pub can_toggle: bool,
    /// Whether the player has a song before this one.
    pub can_previous: bool,
    /// Whether the player has a song after this one.
    pub can_next: bool,
    /// Its cover, by picture address: a small `data:` picture the screen paints beside the song.
    /// Empty while there is none.
    pub artwork: String,
    /// Where the song is, in whole seconds: zero when the player does not say.
    #[serde(default)]
    pub position: i64,
    /// How long it is, in whole seconds: zero when the player does not say or cannot seek, and
    /// the screen shows no rail then.
    #[serde(default)]
    pub length: i64,
}

/// The battery, as the lock screen says it.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct BatteryStatus {
    /// How full it is, in percent, when the device says.
    pub percent: Option<i64>,
    /// Whether it is on the charger.
    pub charging: bool,
    /// About to give out on its own: low enough, and not charging.
    pub failing: bool,
}

/// What kind of link the machine's traffic leaves on.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    tilo_resource::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// Nothing is connected.
    #[default]
    Offline,
    /// A cable.
    Wired,
    /// Wi-Fi.
    Wifi,
}

/// The link the machine's traffic leaves on: its kind draws the glyph, its name the words beside
/// it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct LinkStatus {
    pub kind: LinkKind,
    /// What the connection is called: the network's name on Wi-Fi, the profile's on a cable.
    pub name: Option<String>,
}

/// What the device says about itself, shown under the prompt.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Status {
    /// The link this machine's traffic leaves on, when the session read one.
    pub link: Option<LinkStatus>,
    /// The battery, when the machine has one.
    pub battery: Option<BatteryStatus>,
    /// The keyboard layout in use, when the session names it (`DE`).
    pub layout: Option<String>,
    /// The layout a press on the switch goes to, when there is one.
    pub next_layout: Option<String>,
    /// How many layouts there are: with more than one, the screen offers to switch.
    pub layouts: i64,
    /// Whether the session lets this screen suspend, restart or shut down.
    pub power: bool,
    /// Notifications the person has not read yet, as the bar's bell counts them: the screen says
    /// how many wait beyond the unlock.
    pub notifications: i64,
}

/// Why the last password did not unlock, as the session says it: the screen says it in the
/// person's own language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnlockRefusal {
    /// The field was empty, so there was nothing to hand over.
    NoPassword,
    /// The password did not unlock.
    WrongPassword,
    /// The password could not be checked, and the screen stays locked.
    Unavailable,
}

/// One display the lock screen stands on, in the screen's own logical pixels: the corner of the
/// rectangle every display makes is its origin.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct LockDisplay {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

/// What the lock screen shows: plain data the session keeps current.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Lock {
    /// The time, as the person reads clocks.
    pub clock: String,
    /// The day under it, as a date the view writes in the person's own style and language.
    pub date: jiff::civil::Date,
    /// Whose session this is: the name they go by.
    pub person: String,
    /// The colour their face wears, `rrggbb`, as their own avatar on the bar wears it.
    pub colour: Option<String>,
    /// Why the last password did not unlock.
    pub error: Option<UnlockRefusal>,
    /// The password is being checked.
    pub checking: bool,
    /// What the device says about itself.
    pub status: Status,
    /// What plays, while a player says.
    pub media: Option<Media>,
    /// No one has touched the machine for a while: the screen shows the artwork alone until a key,
    /// a press or a finger brings the prompt back.
    pub quiet: bool,
    /// The password was accepted: the screen leaves, and the lock lifts once it has.
    pub unlocking: bool,
    /// The displays the screen stands on: the first is the one the person works on, which takes
    /// the prompt; every other one shows the artwork alone. Empty: the screen is one display.
    pub screens: Vec<LockDisplay>,
}

/// The lock screen as the device publishes it: `device.lock_screen`.
#[must_use]
pub fn lock_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Lock, LockEffect>("lock", "Lock screen")
}
