//! The workspace's published tree as a caller names it: an address of nested
//! resources ending in an action, the names a resource goes by among the
//! others under its parent, and which resource or action a name picks.
//!
//! Every way in reads the tree through these: MCP, the REST API, the command
//! line and tilolang. A resource's type is a property of it, not a level of
//! an address: an address is resources inside resources, as deep as they nest.

mod address;
#[cfg(feature = "walk")]
pub mod answers;
mod cursor;
#[cfg(feature = "walk")]
mod found;
mod level;
#[cfg(feature = "walk")]
mod ls;
mod names;
mod node;
mod pick;
#[cfg(feature = "walk")]
mod read;
mod target;
mod walk;

pub use address::{Address, Segment};
pub use cursor::LsCursor;
#[cfg(feature = "walk")]
pub use found::{FoundPaths, Searched, apps_named, split_reference};
pub use level::read_on;
#[cfg(feature = "walk")]
pub use ls::{
    Call, CallAsk, Calling, Declared, Forms, LsAsk, PlainForms, Walk, Walked, action_named,
    action_row, browsable, opens_a_file, starts_app,
};
pub use names::{
    BOUND_PREFIX, app_meant, bind_choices, bound_key, close_matches, folded, path_name,
};
pub use node::{
    Level, LevelPages, Names, Node, PageMark, Titles, count_titles, distinct_children, level_after,
    level_of, place_among, row_offset, shared_names, spanned,
};
pub use pick::{
    TypeNames, action_rank, is_program_form, named_beyond_its_start, not_allowed, only_by_id, pick,
    pick_action, pick_action_anywhere, published_on, rank, reads_action,
};
#[cfg(feature = "walk")]
pub use read::{Call as ReadCall, ReadAsk, ReadHost, ReadSource, Reading};
pub use target::Called;
pub use walk::{
    ANSWER_WAIT, AppRef, Asker, DEEP_READS, FILES_APP, InstalledApp, LEVEL_PAGES, LISTED_NEAR,
    Levels, ListingResolution, Pause, RESOLVED_PATHS, RESTART_PAUSE_MAX, ROOT_PEEK, Resolved, Tree,
    Unresolved, app_named, app_names, app_of, as_the_service, below_app, is_device_resource,
    is_window, kept_by, list_names, list_or_none, listed_as, names_a_type, names_files,
    not_running, restart_pause, type_address, within,
};

/// How many names an error lists before it stops.
pub const NAMES_LISTED: usize = 12;

/// The close matches an action no resource offers is told with.
pub const CLOSE_MATCHES: usize = 5;
