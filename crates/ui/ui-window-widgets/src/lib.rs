//! Window and overlay widgets: floating windows, stages and page transitions, sidebars and document viewports, docks, chrome bodies, boards, and the cards other people's windows show as. A window builds these beside the toolkit's components, and codes that arrange windows reach them here rather than through `tilo-ui`.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::collapsible_if,
    clippy::indexing_slicing,
    clippy::manual_midpoint,
    clippy::or_fun_call,
    clippy::redundant_clone,
    clippy::redundant_closure_for_method_calls,
    clippy::semicolon_if_nothing_returned,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::unnecessary_literal_bound,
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

pub mod board;
pub mod chrome_body;
pub mod columns;
mod decorator;
pub mod disclosure_band;
pub mod docked;
pub mod document_viewport;
pub mod embedded;
pub mod floating_window;
pub mod follow_frame;
pub mod fullscreen_view;
pub mod magnify;
pub mod page_preview;
pub mod page_sidebar;
pub mod page_slide;
pub mod peer_pointers;
pub mod row_menu;
pub mod rule;
pub mod stage;
pub mod swapped;
pub mod window_preview;

pub use columns::Columns;
pub use embedded::Embedded;
pub use follow_frame::{FollowFrame, FollowFrameProps};
pub use peer_pointers::{PeerPointerProps, PeerPointers, PeerPointersProps};
pub use row_menu::RowMenu;
pub use swapped::Swapped;
pub use window_preview::{Previews, WindowPreview, WindowPreviewProps};
pub use {
    board::Board, board::BoardCardProps, board::BoardDrop, board::BoardListProps, board::BoardProps,
};
pub use {
    chrome_body::ChromeBody, chrome_body::ChromeEdge, chrome_body::ChromeProps,
    chrome_body::ChromeShape,
};
pub use {disclosure_band::DisclosureBand, disclosure_band::DisclosureBandProps};
pub use {docked::Docked, docked::DockedProps};
pub use {
    document_viewport::ContentDraw, document_viewport::DEFAULT_MAX_ZOOM,
    document_viewport::DEFAULT_MIN_ZOOM, document_viewport::DEFAULT_PADDING,
    document_viewport::DEFAULT_PAN_STEP, document_viewport::DocumentViewport,
    document_viewport::PAN_SLOP, document_viewport::SmallContentAlign,
    document_viewport::ViewportState, document_viewport::ViewportZoom,
};
pub use {
    floating_window::FloatingWindow, floating_window::MIN_HEIGHT, floating_window::MIN_WIDTH,
    floating_window::TITLE_BAR_HEIGHT,
};
pub use {fullscreen_view::Fullscreen, fullscreen_view::FullscreenProps, fullscreen_view::Screen};
pub use {magnify::Magnify, magnify::MagnifyProps};
pub use {page_preview::PagePreview, page_preview::PagePreviewProps};
pub use {
    page_sidebar::DeclaredRail, page_sidebar::PageSidebar, page_sidebar::PageSidebarEvent,
    page_sidebar::PageSidebarProps,
};
pub use {page_slide::PageSlide, page_slide::PageSlideProps};
pub use {rule::Rule, rule::RuleProps};
pub use {stage::Stage, stage::StagePinProps, stage::StageProps};

include!(concat!(env!("OUT_DIR"), "/component_registry.rs"));

/// The widgets this crate describes, which a window builds by name beside the toolkit's
/// (`tilo_ui::component_catalogue::TOOLKIT`).
pub static COMPONENTS: tilo_ui_base::component::Set = tilo_ui_base::component::Set {
    entries: generated_entries,
    parts: GENERATED_PARTS,
    enums: window_enums,
};

fn window_enums() -> Vec<tilo_ui_base::component::EnumDescription> {
    vec![]
}

/// The board's own estimate of a card's height, for the layout a view's tests check.
#[cfg(any(test, feature = "test-support"))]
pub use board::card_estimate_for_tests;
