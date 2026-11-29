//! The capture studio as the session publishes it: the bar that takes a
//! screenshot, records the screen or keeps the last half minute, and the
//! actions anyone can take on it.
//!
//! The studio keeps no document: what it shows is the desktop's windows and
//! what came of the captures it asked for, lent to it
//! ([`crate::captures::link`]), and what the person did reaches the session as
//! its asks and as these published actions.

use tilo_actions::ResourceSpec;
use tilo_resource::{Effect, LiveRow, Model, resource};

/// The resource the capture studio's actions are published on, which a key
/// that takes a screenshot addresses.
pub const RESOURCE: &str = "desktop:captures";

/// The resource's type, as a package reads it (`session.captures`).
pub const KIND: &str = "captures";
/// The app whose package the resource is described in: the captures app's.
pub const APP_ID: &str = "so.tilo.captures";

/// The studio resource, where its actions are published, so a
/// keyboard shortcut, the palette, an agent and a script take a screenshot
/// or start a recording through the same actions the bar's own controls
/// use. It holds nothing.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Capture {}

#[resource(kind = "captures")]
impl Capture {}

/// What anyone can do with the capture studio. Captures run on this device:
/// what they make is a file here, and nothing of what they show leaves it.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.captures")]
pub enum CaptureEffect {
    /// Open capture studio
    ///
    /// On the kind of capture `mode` names, as the person's own chord opens
    /// it; on the last kind used when left out.
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "camera")]
    Open {
        /// What to capture: a screenshot, a recording or a picture in a
        /// picture.
        #[param("What to capture: screenshot, recording or picture_in_picture")]
        mode: Option<ui::floating_surface::CaptureStudioProtocolMode>,
    },
    /// Take a screenshot
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "camera")]
    Screenshot {
        /// What is captured: `display`, `window` or `region`
        /// (the last selection made in the studio).
        source: Option<String>,
        /// The window, by the identifier the compositor lists it under
        /// (the focused one when left out).
        window: Option<String>,
    },
    /// Record the screen
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "circle-dot")]
    Record {
        /// What is recorded: `display`, `window` or `region`
        /// (the last selection made in the studio).
        source: Option<String>,
        /// The window, by the identifier the compositor lists it under
        /// (the focused one when left out).
        window: Option<String>,
    },
    /// Stop recording
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "square")]
    StopRecording,
    /// Pause recording
    ///
    /// What is recorded skips the time; the file goes on from where it was.
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "pause")]
    PauseRecording,
    /// Resume recording
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "play")]
    ResumeRecording,
    /// Save the last half minute
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "history")]
    SaveReplay,
    /// Annotate the last screenshot
    ///
    /// Opens the markup editor on the screenshot just taken, where the
    /// person draws on it and keeps or sends the marked picture as the
    /// screenshot itself. A stroke given here is drawn on it as a drag with
    /// that tool is, so a shortcut, the palette or an agent marks the
    /// picture a person does; `keep` saves it at once, as the editor's Save
    /// does.
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "pencil")]
    Annotate {
        /// The shape to draw: `pen`, `highlighter`, `arrow`, `rectangle` or
        /// `redact`. Nothing drawn without one.
        #[param("The shape to draw: pen, highlighter, arrow, rectangle or redact")]
        shape: Option<String>,
        /// The ink, as `#rrggbb` in the picture's own pixels: the tool's own
        /// colour without.
        #[param("The ink, as #rrggbb (the tool's own colour without)")]
        color: Option<String>,
        /// The line's width in the picture's own pixels: the tool's own
        /// without.
        #[param("The line's width in the picture's pixels (the tool's own without)")]
        width: Option<f32>,
        /// The points it is drawn through, each `x,y` in the picture's own
        /// pixels: one is a dot, two or more a line. A redaction spans its
        /// first and last.
        #[param("The points, each x,y in the picture's pixels")]
        points: Option<Vec<String>>,
        /// Whether to keep the marked picture now, rather than open the
        /// editor for more marks.
        #[param("Whether to keep the marked picture now, rather than open the editor")]
        keep: Option<bool>,
    },
}

/// The capture studio's resource, as the session publishes it: the actions a
/// key, the palette, an agent or a script takes, and what the bar's view reads.
pub(crate) fn resource_spec() -> ResourceSpec {
    tilo_service::offer::<CaptureEffect>(
        LiveRow::typed::<Capture>(RESOURCE, crate::i18n::t("session-resource-captures"))
            .into_resource(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_capture_action_is_published_by_its_name() {
        let ids: Vec<&str> = [
            CaptureEffect::Open { mode: None },
            CaptureEffect::Screenshot {
                source: None,
                window: None,
            },
            CaptureEffect::Record {
                source: None,
                window: None,
            },
            CaptureEffect::StopRecording,
            CaptureEffect::PauseRecording,
            CaptureEffect::ResumeRecording,
            CaptureEffect::SaveReplay,
            CaptureEffect::Annotate {
                shape: None,
                color: None,
                width: None,
                points: None,
                keep: None,
            },
        ]
        .iter()
        .map(Effect::id)
        .collect();
        assert_eq!(
            ids,
            [
                "open",
                "screenshot",
                "record",
                "stop-recording",
                "pause-recording",
                "resume-recording",
                "save-replay",
                "annotate"
            ]
        );
    }
}
