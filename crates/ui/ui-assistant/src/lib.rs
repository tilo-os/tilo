//! Assistant surfaces: the resource and action surface a small app hands the host. A window builds these beside the toolkit's components.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::needless_pass_by_value,
    clippy::redundant_clone,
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

pub mod resource_actions;

include!(concat!(env!("OUT_DIR"), "/component_registry.rs"));

/// The widgets this crate describes, which a window builds by name beside the toolkit's
/// (`tilo_ui::component_catalogue::TOOLKIT`).
pub static COMPONENTS: tilo_ui_base::component::Set = tilo_ui_base::component::Set {
    entries: generated_entries,
    parts: GENERATED_PARTS,
    enums: assistant_enums,
};

fn assistant_enums() -> Vec<tilo_ui_base::component::EnumDescription> {
    vec![]
}
