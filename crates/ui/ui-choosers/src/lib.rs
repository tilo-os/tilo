//! The toolkit's asking surfaces: the file-open surface, the find controls, guided pages and the inline permission prompt. A window builds these beside the toolkit's components, and codes that ask reach them here rather than through `tilo-ui`.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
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

pub mod file_open;
pub mod find_controls;
pub mod guided_page;
pub mod permission_prompt;
mod web;

pub use {file_open::FileOpenEvent, file_open::FileOpenSurface};
pub use {find_controls::FindControls, find_controls::FindControlsProps};
pub use {guided_page::GuidedPage, guided_page::GuidedPageProps};
pub use {
    permission_prompt::PROMPT_HEIGHT, permission_prompt::PermissionPrompt,
    permission_prompt::PromptChoice,
};

include!(concat!(env!("OUT_DIR"), "/component_registry.rs"));

/// The widgets this crate describes, which a window builds by name beside the toolkit's
/// (`tilo_ui::component_catalogue::TOOLKIT`).
pub static COMPONENTS: tilo_ui_base::component::Set = tilo_ui_base::component::Set {
    entries: generated_entries,
    parts: GENERATED_PARTS,
    enums: choosers_enums,
};

fn choosers_enums() -> Vec<tilo_ui_base::component::EnumDescription> {
    vec![]
}
