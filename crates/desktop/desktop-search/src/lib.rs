//! Desktop search shared by every Tilo desktop: the native shell's palette
//! and the portable desktop surface rank, group and present results with
//! this one implementation.
//!
//! - [`rank`]: per-provider field scores on the shared ranker; the
//!   cross-provider merge and kind grouping are [`ui::search::system`]'s.
//! - [`model`] and [`providers`]: the portable query model and the sources a
//!   desktop can search without a compositor (applications from the manifest
//!   registry, open windows, application actions and content, recent
//!   choices, host commands).
//! - [`palette`]: the toolkit's command palette over those sources.
//! - [`window`]: one window's own search, over what it publishes.
//! - [`answers`]: what a query that is not a name answers: a sum, a unit
//!   conversion, an address, the web searches it can be.
//! - [`indexed`]: what apps hold, as the device's search index answers it.
//! - `files_index` and `home_files` (feature `indexes`): the person's home
//!   folder by name and by content, which the session keeps and answers the
//!   device's search with.
//! - [`availability`]: what the manifest registry knows of each app: where
//!   it runs, its category and the words people know it by.
//! - [`usage`] and [`preferences`]: what the person chose before, and the
//!   sources they switched off; the host keeps both.
//! - [`i18n`]: the palette's own copy, in the desktop's language.
//! - Feature `settings`: Settings' pages and the settings on them, from
//!   Settings' own index — every desktop's search offers them, the page's
//!   too, each listing the pages its build has.
//! - Feature `catalogue` (native): the apps a person can get, from the
//!   catalogue the Store reads.

pub mod answers;
pub mod availability;
#[cfg(feature = "indexes")]
pub mod files_index;
#[cfg(feature = "indexes")]
pub mod home_files;
pub mod i18n;
pub mod indexed;
pub mod model;
pub mod names;
pub mod palette;
pub mod preferences;
pub mod providers;
pub mod rank;
pub mod usage;
pub mod window;
pub mod workers;

use std::path::Path;

/// The `file://` address of `path`, as a row names a file it opens.
#[must_use]
pub fn file_uri(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut uri = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                uri.push(char::from(byte));
            }
            other => {
                let _ = write!(uri, "%{other:02X}");
            }
        }
    }
    uri
}

/// The parameter each app's actions declare, as its committed surface names them: the handle a
/// caller passes an argument with.
pub use fleet_catalogue::parameters;
pub use model::{
    ALL_APPS_COMMAND, ActionTarget, CHROME_RESOURCE, DESKTOP_APP, Held, Hit, InvokeTarget,
    LaunchPlace, OPEN_ACTION, OPEN_ANCHOR, RECORD_LAUNCH, SHOW_PEOPLE, SearchStream, Source,
    Target, Thing, WORKSPACE_COMMAND_PREFIX, launched_record, on_the_loop, record_launch, search,
    search_stream, the_loop,
};
pub use palette::{ANSWER_POLL, DesktopSearch, SearchData};
pub use preferences::SearchPreferences;
pub use ui::search::system::ResourceKind;
pub use usage::Usage;
pub use workers::SearchWorkers;

/// What the crate's tests wait for a worker: a source answers on a worker
/// thread, so a test drives frames until it has, rather than assuming the
/// answer is in the frame that asked.
#[cfg(test)]
pub(crate) mod tests {
    use tilo_process_services::time::Duration;

    pub(crate) const SETTLE: Duration = Duration::from_secs(20);
}
