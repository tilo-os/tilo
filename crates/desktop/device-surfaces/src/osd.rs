//! The hardware keys' readout as the device publishes it.

use serde::{Deserialize, Serialize};
use tilo_resource::NoEffect;

/// One readout: what it reads, whether it has a level or is said in words, and the display it
/// answers on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
pub struct Readout {
    /// Whether the pill stands now; false once its hold ran out, so the shell draws nothing.
    pub visible: bool,
    /// What changed: `volume`, `brightness`, `keyboard-backlight`, `microphone`, `airplane-mode`,
    /// `touchpad`, `play`, `pause`, `next-track`, `previous-track`, `stop`, `no-backlight`,
    /// `night-light`, `do-not-disturb`, `magnifier`, `captured-keys`, `pointer-released` or
    /// `input-source`.
    pub kind: String,
    /// The level a level readout shows, from 0 to 1; none for a readout said in words.
    pub level: Option<f64>,
    /// Whether what it reads is on: false when the sound is muted or the level is off.
    pub on: bool,
    /// The device a level is about, the song a transport readout names, or the input source that
    /// now types. None when the kind alone says it.
    pub name: Option<String>,
    /// The glyph the level is about (`speaker`, `headphones`, `display`, `keyboard`).
    pub glyph: Option<String>,
    /// The chord that asked for it, where a shortcut did.
    pub chord: Option<String>,
    /// Where the readout stands on its display: `bottom`, where a glance finds it, or `top` when
    /// the person is typing along the bottom edge and the pill would cover the line.
    pub placement: String,
    /// The display whose key changed it, by connector.
    pub display: Option<String>,
    /// What the pill calls it, in the person's language: the device's name, or the kind's own
    /// word where no device is named.
    pub label: String,
    /// The value a level reads, in the person's language: "65%", "Muted", "Off".
    pub value: Option<String>,
    /// The longest the value column ever reads, so the pill keeps one shape.
    pub value_widest: Option<String>,
    /// The whole line a person who cannot see the pill is told.
    pub spoken: Option<String>,
}

/// The readout as a view of another language reads it (`device.osd`).
#[must_use]
pub(crate) fn surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Readout, NoEffect>("osd", "Osd")
}
