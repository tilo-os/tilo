//! The capture studio's value types: what a screenshot or a recording is of, where what it takes
//! goes, and what a view of the studio reads of it. The studio itself is a tilolang package
//! (`apps/tl/captures`), run by the session.

pub mod types;

pub use types::{
    AudioCaptureMode, CaptureDestination, CaptureMode, CapturePreview, CaptureTarget, RegionAnchor,
    ScreenshotKept, ScreenshotSendDevice, SourceMode,
};

impl From<tilo_ui_chrome::floating_surface::CaptureStudioProtocolMode> for CaptureMode {
    fn from(mode: tilo_ui_chrome::floating_surface::CaptureStudioProtocolMode) -> Self {
        use tilo_ui_chrome::floating_surface::CaptureStudioProtocolMode;
        match mode {
            CaptureStudioProtocolMode::Screenshot => Self::Screenshot,
            CaptureStudioProtocolMode::Recording => Self::Recording,
            CaptureStudioProtocolMode::PictureInPicture => Self::Pip,
        }
    }
}
