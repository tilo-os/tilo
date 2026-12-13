//! Media widgets: image viewers, slideshows, call tiles, screen mirrors and level meters. A window builds these beside the toolkit's components, and codes that show media reach them here rather than through `tilo-ui`.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::items_after_statements,
    clippy::redundant_clone,
    clippy::useless_conversion,
    reason = "the arithmetic, casts and indexing this widget does are its own"
)]
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        clippy::float_cmp,
        clippy::string_slice,
        clippy::unreachable,
        reason = "in a test these are the assertion, not a hazard"
    )
)]

pub mod call_tile;
pub mod image_viewer;
pub mod image_viewer_component;
pub mod level_meter;
pub mod screen_mirror;
pub mod slideshow_component;
mod web;
pub use image_viewer::ImageViewer;
pub use screen_mirror::{ScreenMirror, ScreenMirrorProps, ScreenMirrorWindowProps};
pub use {
    call_tile::CallSource, call_tile::CallTile, call_tile::CallTileProps, call_tile::call_address,
    call_tile::call_slot,
};
pub use {image_viewer_component::ImageViewerProps, image_viewer_component::ZoomableImage};
pub use {
    level_meter::LevelMeter, level_meter::LevelMeterFace, level_meter::LevelMeterProps,
    level_meter::MeterState,
};
pub use {slideshow_component::Slideshow, slideshow_component::SlideshowProps};

include!(concat!(env!("OUT_DIR"), "/component_registry.rs"));

/// The widgets this crate describes, which a window builds by name beside the toolkit's
/// (`tilo_ui::component_catalogue::TOOLKIT`).
pub static COMPONENTS: tilo_ui_base::component::Set = tilo_ui_base::component::Set {
    entries: generated_entries,
    parts: GENERATED_PARTS,
    enums: media_enums,
};

fn media_enums() -> Vec<tilo_ui_base::component::EnumDescription> {
    vec![]
}
