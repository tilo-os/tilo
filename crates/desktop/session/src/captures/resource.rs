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
        /// (the region drawn in the studio when left out).
        source: Option<String>,
        /// The window, by the identifier the compositor lists it under
        /// (the focused one when left out).
        window: Option<String>,
        /// The areas of the display a region capture takes, each
        /// `x,y,width,height` in the display's own logical pixels. The
        /// selection the person drew is used when left out.
        #[param("The areas to capture, each x,y,width,height in the display's pixels")]
        regions: Option<Vec<String>>,
        /// Whether the pointer is drawn into what is captured.
        #[param("Whether the pointer is drawn into what is captured")]
        pointer: Option<bool>,
        /// Where what is captured goes: `file`, `clipboard` or `both`.
        #[param("Where what is captured goes: file, clipboard or both")]
        destination: Option<String>,
    },
    /// Record the screen
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "circle-dot")]
    Record {
        /// What is recorded: `display`, `window` or `region`
        /// (the region drawn in the studio when left out).
        source: Option<String>,
        /// The window, by the identifier the compositor lists it under
        /// (the focused one when left out).
        window: Option<String>,
        /// The areas of the display a region recording takes, each
        /// `x,y,width,height` in the display's own logical pixels. The
        /// selection the person drew is used when left out.
        #[param("The areas to record, each x,y,width,height in the display's pixels")]
        regions: Option<Vec<String>>,
        /// What sound is recorded with it: `none`, `system`, `microphone` or
        /// `system-and-microphone`.
        #[param("What sound is recorded: none, system, microphone or system-and-microphone")]
        audio: Option<String>,
        /// Whether the pointer is drawn into what is recorded.
        #[param("Whether the pointer is drawn into what is recorded")]
        pointer: Option<bool>,
    },
    /// Choose what the bar makes
    ///
    /// What the person picked on the bar, as the keys that take it read it: a view of the studio
    /// asks it as the person changes the bar, and the session keeps it so Enter and the arrow
    /// keys act on what the bar shows.
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "camera")]
    Choose {
        /// What to make: `screenshot`, `recording` or `picture_in_picture`.
        output: Option<String>,
        /// What of the desktop: `display`, `window`, `region` or `strip`.
        source: Option<String>,
        /// The areas, each `x,y,width,height` in the display's pixels.
        regions: Option<Vec<String>>,
        /// How `regions` changes what the bar holds: `set` replaces them all, `add` appends, and
        /// `replace-last` replaces the last drawn; `none` changes nothing.
        mode: Option<String>,
        /// Whether the pointer is drawn into what is captured.
        pointer: Option<bool>,
        /// What sound a recording takes: `none`, `system`, `microphone` or
        /// `system-and-microphone`.
        audio: Option<String>,
        /// Where a screenshot goes: `file`, `clipboard` or `both`.
        destination: Option<String>,
        /// Whether the bar waits on the person to pick where a screenshot goes: its receipt stays
        /// while it does.
        busy: Option<bool>,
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
    /// Keep the last half minute
    ///
    /// From now on the buffer keeps the last half minute of the desktop ready to
    /// clip, with the sound named; saving it needs no second encode.
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "history")]
    KeepReplay {
        /// What sound the buffer records: `none`, `system`, `microphone` or
        /// `system-and-microphone`.
        #[param(
            "What sound the buffer records: none, system, microphone or system-and-microphone"
        )]
        audio: Option<String>,
    },
    /// Stop keeping the last half minute
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "square")]
    StopReplay,
    /// Offer the last screenshot to a device, or save it into this workspace's files
    ///
    /// `to` is `device:<id>`, as the studio's reading lists the devices, or
    /// `workspace` for this workspace's `Screenshots` folder.
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "send")]
    Send {
        /// `device:<id>`, or `workspace`
        #[param("The device (device:<id>), or workspace")]
        to: String,
    },
    /// Copy the last screenshot to the clipboard again
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "copy")]
    CopyLast,
    /// Open the last capture in the person's app for it
    ///
    /// The last screenshot while its receipt shows, else the recording that
    /// ended.
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "external-link")]
    OpenLast,
    /// Show the last capture in Files
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "folder")]
    RevealLast,
    /// Put the capture studio away
    ///
    /// The bar, what it says and its receipts go down, as Escape takes them.
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "x")]
    Dismiss,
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
    /// Undo the last mark
    ///
    /// Takes the last mark off the picture the editor draws on, as the person's own undo does:
    /// the record's change is taken back, and the view shows it without it.
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "arrow-left")]
    MarkupUndo,
    /// Redo the last undone mark
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "arrow-right")]
    MarkupRedo,
    /// Keep the marked picture
    ///
    /// Writes the picture with every mark on it as a screenshot of its own, as the editor's Save
    /// does, and puts the editor away.
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "download")]
    MarkupKeep,
    /// Copy the marked picture
    ///
    /// Copies the picture with every mark on it, as the editor's Copy does.
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "copy")]
    MarkupCopy,
    /// Close the markup editor
    ///
    /// Puts the editor away and keeps nothing of what was marked, as its Close does.
    #[effect(kind = "outside")]
    #[effect(own_device, attended, icon = "x")]
    MarkupCancel,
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
                regions: None,
                pointer: None,
                destination: None,
            },
            CaptureEffect::Record {
                source: None,
                window: None,
                regions: None,
                audio: None,
                pointer: None,
            },
            CaptureEffect::Choose {
                output: None,
                source: None,
                regions: None,
                mode: None,
                pointer: None,
                audio: None,
                destination: None,
                busy: None,
            },
            CaptureEffect::StopRecording,
            CaptureEffect::PauseRecording,
            CaptureEffect::ResumeRecording,
            CaptureEffect::SaveReplay,
            CaptureEffect::KeepReplay { audio: None },
            CaptureEffect::StopReplay,
            CaptureEffect::Send { to: String::new() },
            CaptureEffect::CopyLast,
            CaptureEffect::OpenLast,
            CaptureEffect::RevealLast,
            CaptureEffect::Dismiss,
            CaptureEffect::Annotate {
                shape: None,
                color: None,
                width: None,
                points: None,
                keep: None,
            },
            CaptureEffect::MarkupUndo,
            CaptureEffect::MarkupRedo,
            CaptureEffect::MarkupKeep,
            CaptureEffect::MarkupCopy,
            CaptureEffect::MarkupCancel,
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
                "choose",
                "stop-recording",
                "pause-recording",
                "resume-recording",
                "save-replay",
                "keep-replay",
                "stop-replay",
                "send",
                "copy-last",
                "open-last",
                "reveal-last",
                "dismiss",
                "annotate",
                "markup-undo",
                "markup-redo",
                "markup-keep",
                "markup-copy",
                "markup-cancel"
            ]
        );
    }
}
