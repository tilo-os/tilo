//! The capture studio as a view reads it: one reading, what the bar shows and
//! what came of the captures it took. The bar's own choices — which target, a
//! delay, the ink a stroke is drawn in — belong to the view; what the session
//! did with them is here.
//!
//! Words are not here: a view says them in the person's language, from the kinds
//! this carries (`capture-failed-not-written` with its cause, a refusal by its
//! name). A reading of sentences would be the session speaking for the app.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a rectangle of the desktop, in logical pixels, far from the integers' limits"
)]

use serde::{Deserialize, Serialize};

use crate::captures::link::{Choice, Failure, Finished, Kept, Recording, Refusal, Scene, Sent};
use crate::captures::presentation::Presentation;

/// What the capture studio shows now, as its view reads it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    /// Something of the studio is drawn: the bar, or its leave.
    pub open: bool,
    /// Which opening this is: a view shows each one afresh.
    pub opening: u64,
    /// The display the studio stands over, `[x, y, width, height]` in the
    /// desktop's logical pixels, so a view turns its own fractions into the
    /// display's pixels and names what it drew to the session.
    pub display: [i32; 4],
    /// The room the shell's dock takes at the foot of that display, in logical pixels: the bar
    /// stands above it rather than over it. Zero where the shell has no dock.
    pub foot: i32,
    /// What an app asked the person to select: `window` or `area`, else empty.
    pub asking: String,
    /// What the studio was opened on: `screenshot`, `recording`,
    /// `picture_in_picture`, else empty for the last kind used.
    pub opens_on: String,
    /// The windows a capture may take, focused first.
    pub windows: Vec<Window>,
    /// The area a recording takes, as `x, y, width, height` in turn for each, in the
    /// desktop's logical pixels: empty while nothing records.
    pub scope: Vec<i32>,
    /// The areas the person drew on the bar, as `x, y, width, height` in turn for each, in
    /// the display's own logical pixels: what the selector outlines and the keys adjust.
    pub selection: Vec<i32>,
    /// Whether the machine's own sound and a microphone may be taken.
    pub system_audio: bool,
    pub microphone: bool,
    /// The last screenshot, while its receipt shows.
    pub kept: Option<KeptShown>,
    /// The person's other devices that are here now: who a screenshot may be
    /// sent to.
    pub devices: Vec<Device>,
    /// What became of sending the last screenshot.
    pub sent: Option<SentShown>,
    /// Why the last capture the person took did not come out.
    pub failed: Option<FailedShown>,
    /// The recording that runs.
    pub recording: Option<RecordingShown>,
    /// The recording that ended, while its receipt says what it made of it.
    pub finished: Option<FinishedShown>,
    /// The picture the markup editor draws on, while it is up.
    pub markup: Option<MarkupShown>,
    /// Seconds of the last half minute kept ready to clip; 0 while none is.
    pub replay: u8,
    /// Which sound the buffer records: `none`, `system`, `microphone` or
    /// `system-and-microphone`.
    pub replay_audio: String,
}

/// The picture the markup editor marks up, as its view reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkupShown {
    /// The picture, as the address its bytes are read at (`data:image/png;base64,`).
    pub picture: String,
    /// Its width and height in its own pixels.
    pub width: u32,
    pub height: u32,
}

/// One window a capture may take.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    /// Its identifier, as the compositor lists it.
    pub id: String,
    pub title: String,
    /// The app it is.
    pub app: String,
    /// Its rectangle on the desktop, `[x, y, width, height]` in logical pixels.
    pub rect: [i32; 4],
    /// Whether it is the window in front.
    pub focused: bool,
}

/// One of the person's other devices a screenshot may be sent to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    /// Its name, as the person knows it.
    pub label: String,
}

/// The screenshot the studio kept.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptShown {
    /// The file it was written to.
    pub path: String,
    pub width: u32,
    pub height: u32,
    /// Written to its file.
    pub saved: bool,
    /// Put on the clipboard.
    pub copied: bool,
}

/// The recording that runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingShown {
    pub paused: bool,
    /// Frames the encoder was too far behind to take: what the file is missing.
    pub skipped: u64,
    /// How long it has recorded, the paused time left out.
    pub seconds: u64,
}

/// The recording that ended.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishedShown {
    /// The file it wrote, while one is there.
    pub path: String,
    /// A file is there to play: one that could not be finished carries no
    /// trailer, so it is shown rather than played.
    pub whole: bool,
    pub skipped: u64,
    /// Why the file could not be finished, in the encoder's words; empty when it
    /// was.
    pub failure: String,
}

/// What became of sending the last screenshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentShown {
    /// `offered`, `refused`, `saved` or `not-saved`.
    pub kind: String,
    /// The device it went to (`offered`, `refused`).
    pub device: String,
    /// The name it was saved under in the workspace's files (`saved`).
    pub name: String,
    /// Why it went nowhere: the refusal's name, empty for none.
    pub refusal: String,
    /// The file a refusal is about.
    pub path: String,
    /// What a refusal says in the system's or the device's words.
    pub reason: String,
    /// A Nearby send's limit, and the size that passed it.
    pub limit: u64,
    pub bytes: u64,
}

/// Why a capture the person took did not come out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedShown {
    /// `recording-not-started`, `recording-stopped`, `replay-not-started`,
    /// `replay-stopped`, `sound-lost`, `not-taken`, `not-written`,
    /// `not-copied`, `not-read`, `not-marked`, `clip-not-saved` or
    /// `not-opened`.
    pub kind: String,
    /// What went wrong, in the words of the system it came from.
    pub why: String,
    /// The capture a failure is about.
    pub path: String,
    /// The error a capture could not be opened with.
    pub error: String,
    /// The folder a screenshot could not be written to.
    pub folder: String,
    /// Why the folder refused: `permission`, `no-room`, `read-only`, `folder`
    /// or `other`.
    pub cause: String,
    /// Which failure this is, so taking the same capture twice says it twice.
    pub number: u64,
}

/// The studio as `scene` says it, shown now by `presentation`.
pub(crate) fn shown(scene: &Scene, presentation: &Presentation, choice: &Choice) -> Shown {
    Shown {
        open: presentation.is_drawn(),
        opening: presentation.openings(),
        display: presentation
            .place()
            .map_or([0, 0, 0, 0], |(x, y, w, h)| [x, y, w, h]),
        foot: presentation.foot(),
        asking: match scene.asking {
            Some(crate::captures::link::Selection::Window) => "window".to_owned(),
            Some(crate::captures::link::Selection::Area) => "area".to_owned(),
            None => String::new(),
        },
        opens_on: match scene.opens_on {
            Some(tilo_ui_base::capture::CaptureMode::Screenshot) => "screenshot".to_owned(),
            Some(tilo_ui_base::capture::CaptureMode::Recording) => "recording".to_owned(),
            Some(tilo_ui_base::capture::CaptureMode::Pip) => "picture_in_picture".to_owned(),
            None => String::new(),
        },
        scope: scene.scope.iter().flatten().copied().collect(),
        selection: choice
            .regions
            .iter()
            .flat_map(|region| {
                [
                    region.x0 as i32,
                    region.y0 as i32,
                    region.width() as i32,
                    region.height() as i32,
                ]
            })
            .collect(),
        windows: scene
            .windows
            .iter()
            .map(|target| {
                let rect = target.visible_rect;
                Window {
                    id: target.id.clone(),
                    title: target.title.clone(),
                    app: target.app_id.clone(),
                    rect: [
                        rect.x0 as i32,
                        rect.y0 as i32,
                        rect.width() as i32,
                        rect.height() as i32,
                    ],
                    focused: target.focused,
                }
            })
            .collect(),
        system_audio: scene.system_audio,
        microphone: scene.microphone,
        kept: scene.kept.as_ref().map(kept_shown),
        devices: scene
            .devices
            .iter()
            .map(|device| Device {
                id: device.id.clone(),
                label: device.label.clone(),
            })
            .collect(),
        sent: scene.sent.as_ref().map(sent_shown),
        failed: scene.failed.as_ref().map(|failed| FailedShown {
            number: failed.number,
            ..failed_shown(&failed.failure)
        }),
        recording: scene.recording.as_ref().map(RecordingShown::of),
        finished: scene.finished.as_ref().map(finished_shown),
        markup: None,
        replay: scene.replay.unwrap_or(0),
        replay_audio: audio_word(scene.replay_audio),
    }
}

fn kept_shown(kept: &Kept) -> KeptShown {
    KeptShown {
        path: kept.path.display().to_string(),
        width: kept.width,
        height: kept.height,
        saved: kept.kept.saved,
        copied: kept.kept.copied,
    }
}

impl RecordingShown {
    fn of(recording: &Recording) -> Self {
        Self {
            paused: recording.paused,
            skipped: recording.skipped,
            seconds: recording.seconds,
        }
    }
}

fn finished_shown(finished: &Finished) -> FinishedShown {
    FinishedShown {
        path: finished
            .path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        whole: finished.path.is_some() && finished.failure.is_none(),
        skipped: finished.skipped,
        failure: finished.failure.clone().unwrap_or_default(),
    }
}

fn sent_shown(sent: &Sent) -> SentShown {
    match sent {
        Sent::Offered { device } => SentShown {
            kind: "offered".to_owned(),
            device: device.clone(),
            ..SentShown::default()
        },
        Sent::Refused { device, why } => refusal(
            why,
            SentShown {
                kind: "refused".to_owned(),
                device: device.clone(),
                ..SentShown::default()
            },
        ),
        Sent::Saved { name } => SentShown {
            kind: "saved".to_owned(),
            name: name.clone(),
            ..SentShown::default()
        },
        Sent::NotSaved { why } => refusal(
            why,
            SentShown {
                kind: "not-saved".to_owned(),
                ..SentShown::default()
            },
        ),
    }
}

fn refusal(why: &Refusal, mut shown: SentShown) -> SentShown {
    let (refusal, path) = match why {
        Refusal::SyncOff => ("sync-off", String::new()),
        Refusal::Offline => ("offline", String::new()),
        Refusal::Gone { path } => ("gone", path.display().to_string()),
        Refusal::NotKept => ("not-kept", String::new()),
        Refusal::NoFolder { path } => ("no-folder", path.display().to_string()),
        Refusal::TooLarge { bytes, limit } => {
            shown.bytes = *bytes;
            shown.limit = *limit;
            ("too-large", String::new())
        }
        Refusal::NoWorkspace => ("no-workspace", String::new()),
        Refusal::NoFileName { path } => ("no-file-name", path.display().to_string()),
        Refusal::CreateFailed { folder, error } => {
            shown.reason.clone_from(error);
            ("create-failed", folder.display().to_string())
        }
        Refusal::NotSaved(error) => {
            shown.reason.clone_from(error);
            ("save-failed", String::new())
        }
        Refusal::NoFreeName { folder } => ("too-many", folder.display().to_string()),
        Refusal::Refused(reason) => {
            shown.reason.clone_from(reason);
            ("refused", String::new())
        }
    };
    shown.refusal = refusal.to_owned();
    shown.path = path;
    shown
}

fn failed_shown(failure: &Failure) -> FailedShown {
    let (kind, why) = match failure {
        Failure::RecordingNotStarted(why) => ("recording-not-started", why.clone()),
        Failure::RecordingStopped(why) => ("recording-stopped", why.clone()),
        Failure::ReplayNotStarted(why) => ("replay-not-started", why.clone()),
        Failure::ReplayStopped(why) => ("replay-stopped", why.clone()),
        Failure::SoundLost => ("sound-lost", String::new()),
        Failure::NotTaken(why) => ("not-taken", why.clone()),
        Failure::NotWritten { .. } => ("not-written", String::new()),
        Failure::NotCopied(why) => ("not-copied", why.clone()),
        Failure::NotRead(why) => ("not-read", why.clone()),
        Failure::NotMarked(why) => ("not-marked", why.clone()),
        Failure::ClipNotSaved(why) => ("clip-not-saved", why.clone()),
        Failure::NotOpened { .. } => ("not-opened", String::new()),
    };
    let mut shown = FailedShown {
        kind: kind.to_owned(),
        why,
        ..FailedShown::default()
    };
    // The two that name what they are about: the folder that refused the file,
    // and the capture that could not be opened.
    match failure {
        Failure::NotWritten { folder, cause } => {
            shown.folder = folder.display().to_string();
            cause.words().clone_into(&mut shown.cause);
        }
        Failure::NotOpened { path, error } => {
            shown.path = path.display().to_string();
            shown.error.clone_from(error);
        }
        _ => {}
    }
    shown
}

/// Which sound a capture takes, as the reading names it.
fn audio_word(audio: tilo_ui_base::capture::AudioCaptureMode) -> String {
    use tilo_ui_base::capture::AudioCaptureMode as Mode;
    let word = match audio {
        Mode::None => "none",
        Mode::System => "system",
        Mode::Microphone => "microphone",
        Mode::SystemAndMicrophone => "system-and-microphone",
    };
    word.to_owned()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tilo_ui_base::capture::{CapturePreview, ScreenshotKept};

    use super::*;
    use crate::captures::link::{Failed, Finished, Recording, Scene, Sent, Studio};

    /// The studio's reading of `scene`, with its bar put up.
    fn reading(scene: &Scene) -> Shown {
        let studio = Studio::default();
        studio.presentation().open(false);
        shown(scene, studio.presentation(), &Choice::default())
    }

    /// The reading says what the bar shows: the shot it kept, the recording that
    /// runs and what came of the last send, as kinds and values, never as
    /// sentences.
    #[test]
    fn the_reading_says_what_the_bar_shows() {
        let shot = Kept {
            kept: ScreenshotKept::SAVED_AND_COPIED,
            path: PathBuf::from("/home/me/Pictures/Screenshots/one.png"),
            width: 640,
            height: 480,
            preview: CapturePreview {
                columns: 1,
                rows: 1,
                pixels: vec![[1, 2, 3, 255]],
            },
        };
        let read = reading(&Scene {
            kept: Some(shot),
            recording: Some(Recording {
                path: PathBuf::from("/home/me/Videos/one.mov"),
                paused: true,
                skipped: 12,
                seconds: 0,
            }),
            finished: Some(Finished {
                path: Some(PathBuf::from("/home/me/Videos/two.mov")),
                skipped: 3,
                failure: None,
            }),
            sent: Some(Sent::saved("one.png".into())),
            devices: Vec::new(),
            replay: Some(21),
            replay_audio: tilo_ui_base::capture::AudioCaptureMode::System,
            ..Scene::default()
        });
        assert!(read.open, "the bar is up");
        let kept = read.kept.as_ref().expect("the shot it kept");
        assert_eq!(kept.path, "/home/me/Pictures/Screenshots/one.png");
        assert!(kept.saved && kept.copied, "saved and copied");
        let recording = read.recording.as_ref().expect("the recording that runs");
        assert!(recording.paused, "paused as the bar says");
        assert_eq!(recording.skipped, 12);
        let finished = read.finished.as_ref().expect("the recording that ended");
        assert!(finished.whole, "a finished file is whole and plays");
        assert_eq!(finished.path, "/home/me/Videos/two.mov");
        assert_eq!(
            read.sent.as_ref().map(|sent| sent.kind.as_str()),
            Some("saved")
        );
        assert_eq!(
            read.sent.as_ref().map(|sent| sent.name.as_str()),
            Some("one.png")
        );
        assert_eq!(read.replay, 21);
        assert_eq!(read.replay_audio, "system");
    }

    /// A capture that did not come out says which failure it was, and a folder
    /// that refused the file says why, as a kind rather than as the system's
    /// error text.
    #[test]
    fn a_capture_that_did_not_come_out_is_a_kind_and_its_values() {
        let read = reading(&Scene {
            failed: Some(Failed {
                number: 4,
                failure: Failure::NotWritten {
                    folder: PathBuf::from("/pictures"),
                    cause: crate::captures::link::WriteCause::NoRoom,
                },
            }),
            ..Scene::default()
        });
        let failed = read.failed.as_ref().expect("the failure");
        assert_eq!(failed.kind, "not-written");
        assert_eq!(failed.folder, "/pictures");
        assert_eq!(failed.cause, "no-room");
        assert_eq!(
            failed.number, 4,
            "the number tells two alike failures apart"
        );
    }

    /// A recording the encoder could not finish is not whole: it is shown
    /// rather than played.
    #[test]
    fn a_recording_that_could_not_be_finished_is_not_whole() {
        let read = reading(&Scene {
            finished: Some(Finished {
                path: Some(PathBuf::from("/home/me/Videos/half.mov")),
                skipped: 0,
                failure: Some("the muxer failed".to_owned()),
            }),
            ..Scene::default()
        });
        let finished = read.finished.as_ref().expect("the failure");
        assert!(!finished.whole, "a file with no trailer is not whole");
        assert_eq!(finished.failure, "the muxer failed");
    }
}
