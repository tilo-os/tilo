//! The scroll model every view shares: one viewport's offset, gutters, bars, fades and motion,
//! used by the toolkit's scrolling widgets and by a host that paints and scrolls its own content.

pub mod scrollbar;
mod viewport;

pub use scrollbar::{
    BAR_HOLD_MS, BarFade, MIN_THUMB_LEN, PressOutcome, Scrollbar, SurfaceCorners, TRACK_ALPHA,
    TrackMark, clear_of_corners, horizontal_track, paint_thumb, thumb_color, track_color,
    vertical_track,
};
pub use viewport::{ScrollViewport, reveal_offset};

#[cfg(test)]
mod capture_tests;
