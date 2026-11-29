//! The window chrome's widgets: each one's module, and what it exports.

mod decorator;
pub mod sidebar;
pub use {
    sidebar::DEFAULT_DRAWER_BREAKPOINT, sidebar::DEFAULT_DRAWER_DOCKED_WIDTH,
    sidebar::DEFAULT_DRAWER_WIDTH, sidebar::SidebarDrawer, sidebar::SidebarSide,
};
pub mod window_controls;
pub mod window_header;
pub mod window_toolbar_row;
pub use {
    window_header::ColumnFrame, window_header::FurnitureControls,
    window_header::HISTORY_CONTROL_ID, window_header::HeaderStatus, window_header::HistoryOpener,
    window_header::STATUS_ACTION_ID, window_header::StatusAction, window_header::WindowBar,
    window_header::WindowBarPart, window_header::WindowHeader, window_header::WindowHistory,
    window_header::WindowStatus, window_header::merged_row_holds_search,
    window_header::merged_row_width, window_header::merged_row_width_holding,
    window_header::merged_row_width_in, window_header::merged_row_width_with,
};
pub mod tabs;
pub use {
    tabs::AgentMark, tabs::AppKind, tabs::PresenceFaceProps, tabs::TabAuthorProps, tabs::TabBar,
    tabs::TabDescriptor, tabs::TabFaceSpec, tabs::TabHolder, tabs::TabItemProps, tabs::TabMark,
    tabs::TabStrip, tabs::TabStripProps, tabs::draw_app_mark, tabs::pack_point, tabs::unpack_point,
};
mod chat_parts;
pub use {
    chat_parts::EmojiPickerButton, chat_parts::EmojiPickerProps, chat_parts::Quote,
    chat_parts::QuoteProps, chat_parts::ReactionsProps,
};
pub mod reaction_strip;
pub use {
    reaction_strip::ReactionStrip, reaction_strip::ReactionStripWidget,
    reaction_strip::ReactionToggle, reaction_strip::StripHit,
};
pub mod breadcrumb;
pub use {breadcrumb::Breadcrumb, breadcrumb::BreadcrumbProps, breadcrumb::BreadcrumbSegmentProps};
pub mod window_frame;
pub use {window_frame::WindowFrame, window_frame::WindowFrameProps};
pub mod window_search;
pub use {
    window_search::QueryView, window_search::SearchDriver, window_search::SearchHandoff,
    window_search::SearchReach, window_search::SearchableWindow, window_search::WindowSearch,
    window_search::WindowSearchRequest,
};
