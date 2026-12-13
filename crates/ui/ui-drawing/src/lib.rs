//! Drawn surfaces for the toolkit: ink and shapes, hex and diff grids, graph canvases and the canvas navigation hint. A window builds these beside the toolkit's components, and codes that draw reach them here rather than through `tilo-ui`.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::type_complexity,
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

pub mod canvas_navigation_hint;
pub mod diff_grid;
pub mod drawing;
pub mod graph_canvas;
pub mod hex_grid;
mod web;

pub use {canvas_navigation_hint::CanvasNavigation, canvas_navigation_hint::CanvasNavigationHint};
pub use {diff_grid::DiffGrid, diff_grid::DiffGridProps, diff_grid::DiffSide};
pub use {
    drawing::Drawing, drawing::DrawingProps, drawing::Ink, drawing::Meaning, drawing::Shape,
    drawing::Weight,
};
pub use {
    graph_canvas::Connection, graph_canvas::GraphCanvas, graph_canvas::GraphCanvasConnection,
    graph_canvas::GraphCanvasNode, graph_canvas::GraphCanvasProps, graph_canvas::GraphNodeProps,
    graph_canvas::connection_description,
};
pub use {hex_grid::HexColumn, hex_grid::HexGrid, hex_grid::HexGridProps};

include!(concat!(env!("OUT_DIR"), "/component_registry.rs"));

/// The widgets this crate describes, which a window builds by name beside the toolkit's
/// (`tilo_ui::component_catalogue::TOOLKIT`).
pub static COMPONENTS: tilo_ui_base::component::Set = tilo_ui_base::component::Set {
    entries: generated_entries,
    parts: GENERATED_PARTS,
    enums: drawing_enums,
};

fn drawing_enums() -> Vec<tilo_ui_base::component::EnumDescription> {
    vec![
        drawing::shape_description(),
        graph_canvas::connection_description(),
    ]
}
