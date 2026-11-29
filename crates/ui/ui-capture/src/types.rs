//! The capture studio's value types: what a screenshot or a recording is of, where it goes, and
//! what a view of the studio reads of it.

use tilo_ui::vello::kurbo::Rect;

/// What the bar makes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureMode {
    #[default]
    Screenshot,
    Recording,
    Pip,
}

/// What of the desktop a capture takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceMode {
    #[default]
    Region,
    Window,
    Display,
    Strip,
}

/// Where a screenshot goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureDestination {
    File,
    Clipboard,
    FloatingWindow,
    FileAndClipboard,
}

/// The sound a capture takes, if any.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioCaptureMode {
    #[default]
    None,
    System,
    Microphone,
    SystemAndMicrophone,
}

impl AudioCaptureMode {
    /// Whether the system's own sound is recorded with it.
    #[must_use]
    pub fn includes_system(self) -> bool {
        matches!(self, Self::System | Self::SystemAndMicrophone)
    }

    /// Whether a microphone is recorded with it.
    #[must_use]
    pub fn includes_microphone(self) -> bool {
        matches!(self, Self::Microphone | Self::SystemAndMicrophone)
    }
}

/// The thumbnail a receipt shows of the shot it kept: `columns` by `rows` pixels, each R, G, B,
/// A.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturePreview {
    pub columns: u8,
    pub rows: u8,
    pub pixels: Vec<[u8; 4]>,
}

/// What became of the shot: written to its file, put on the clipboard, or both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenshotKept {
    pub saved: bool,
    pub copied: bool,
}

impl ScreenshotKept {
    pub const SAVED_AND_COPIED: Self = Self {
        saved: true,
        copied: true,
    };
    pub const SAVED: Self = Self {
        saved: true,
        copied: false,
    };
    pub const COPIED: Self = Self {
        saved: false,
        copied: true,
    };
}

/// A window a capture may take.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptureTarget {
    pub id: String,
    pub title: String,
    pub app_id: String,
    pub visible_rect: Rect,
    pub virtual_rect: Rect,
    /// Complete semantic page/document/canvas bounds supplied by the app.
    /// Absent for ordinary and foreign windows, where `virtual_rect` remains
    /// the complete surface. Metadata only: execution asks the live window
    /// to paint again so stale geometry never wins.
    pub complete_rect: Option<Rect>,
    pub focused: bool,
    pub on_active_strip: bool,
}

impl CaptureTarget {
    /// The whole of it, where the app says what its content is.
    #[must_use]
    pub fn full_rect(&self) -> Rect {
        self.complete_rect.unwrap_or(self.virtual_rect)
    }
}

/// Where in a window an app asked a region to stand.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionAnchor {
    pub target: String,
    pub local: Rect,
}

/// One of the person's other devices a screenshot may be sent to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotSendDevice {
    pub id: String,
    pub label: String,
}
