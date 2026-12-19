//! The device's night light and its installed apps as it publishes them.

use serde::{Deserialize, Serialize};

/// The night light as a view of another language reads and changes it: whether the screen is warm,
/// and the verb that switches it.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
pub struct NightLightReading {
    /// Whether the screen is warm.
    pub on: bool,
}

/// The screen's night light.
#[derive(Clone, Debug, PartialEq, tilo_resource::Effect)]
#[effect(operation = "so.tilo.session.night-light")]
pub enum NightLightEffect {
    /// Turn the night light on or off
    #[effect(kind = "undoable", label = "session-night-light-toggle")]
    Toggle {
        /// Whether the screen is warm
        #[param("Whether the screen is warm")]
        on: Option<bool>,
    },
}

/// The apps this device lists: what a person does with one, as `session:apps` publishes it.
#[derive(Clone, Debug, PartialEq, tilo_resource::Effect)]
#[effect(operation = "so.tilo.session.apps")]
pub enum AppsEffect {
    /// Uninstall an app from the workspace
    #[effect(kind = "undoable", label = "session-apps-uninstall")]
    Uninstall {
        /// The app's name
        #[param("The app's name")]
        app: String,
    },
}

/// The applications installed on this device, as `session:apps` publishes them: what the
/// launcher lists and opens.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Apps {
    pub installed: Vec<App>,
    /// Desktop entry ids of the Flatpaks the session can launch.
    #[serde(default)]
    pub flatpaks: Vec<String>,
    /// Whether this device has Flatpak, independently of an app's sandbox.
    #[serde(default)]
    pub flatpak_available: bool,
    /// Why this device runs none of a workspace's apps, in the words a person reads; empty when
    /// it can run them.
    #[serde(default)]
    pub refused: String,
}

/// An application installed on this device: its package id, which `open-app` names, its name in
/// the person's language, its glyph, and its category when it named one.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct App {
    pub key: String,
    pub name: String,
    /// The glyph it shows, by the platform icon's kebab-case name.
    pub icon: String,
    /// `work`, `media`, `play` or `system`; empty when it named none.
    pub category: String,
    /// Why the workspace names it but runs no version of it yet, in the person's words: present
    /// for an app that waits, absent for one that runs. A row a peer wrote before this field
    /// reads as not pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<String>,
    /// Whether a workspace this device holds runs it and lets the person remove it there: false
    /// for a program installed only on this computer, which no workspace removes. A row a peer
    /// wrote before this field reads as not removable.
    #[serde(default)]
    pub removable: bool,
}

/// The night light as a view of another language reads it (`device.night_light`).
#[must_use]
pub(crate) fn night_light_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<NightLightReading, NightLightEffect>(
        "night-light",
        "Night light",
    )
}

/// The apps as a view of another language reads and changes them (`device.apps`).
#[must_use]
pub(crate) fn apps_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Apps, AppsEffect>("apps", "Apps")
}
