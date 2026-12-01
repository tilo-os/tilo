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
    /// How full the pill's bar stands, from 0 to 1: a muted volume keeps the bar and empties its
    /// fill; none for a readout said in words.
    pub filled: Option<f64>,
    /// Whether what it reads is on: false when the sound is muted or the level is off.
    pub on: bool,
    /// The device a level is about, the song a transport readout names, or the input source that
    /// now types. None when the kind alone says it.
    pub name: Option<String>,
    /// The glyph the pill leads with, by the platform icon's kebab-case name: the device's own
    /// (`speaker`, `headphones`, `display`, `keyboard`) where it has one, else what the kind is.
    pub icon: Option<String>,
    /// How the glyph is inked: `lit`, `dim` (the thing stands off) or `warn` (it asks for
    /// attention).
    pub tone: String,
    /// Whether the value is drawn dimmed: what it reads stands for nothing, as a muted output
    /// does.
    pub dim: bool,
    /// The chord that asked for it, where a shortcut did, as the keys a person presses: modifiers
    /// first, then the key (`["Ctrl", "Alt", "N"]`).
    pub chord: Option<Vec<String>>,
    /// The displays the pill stands at the top of, by connector: the person types along the
    /// foot of that display, where the pill would cover the line. On every other display it
    /// stands at the foot, where a glance finds it.
    pub at_top: Vec<String>,
    /// The displays it shows on, by connector: those whose state it reports (every display a
    /// Shift-brightness key moved) and the one the person works on. Empty where the session knows
    /// no display, and then it shows on every one.
    pub displays: Vec<String>,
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
