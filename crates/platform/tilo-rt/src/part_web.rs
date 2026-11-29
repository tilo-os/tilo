//! The part of a browser page: the page's one runtime, which is the part.

use crate::AppRuntime;

/// A page's one runtime, which serves everything it runs.
pub fn part() -> &'static AppRuntime {
    crate::app()
}

/// [`part()`], which a page always has.
///
/// # Errors
/// Never: a page starts no thread that could fail.
#[allow(
    clippy::unnecessary_wraps,
    reason = "the same signature as native builds, where starting the part's runtime can fail"
)]
pub fn try_part() -> Result<&'static AppRuntime, crate::Error> {
    crate::try_app()
}

/// Resolves when the part ends: never, since a page's part is the page, and nothing it runs
/// outlives it.
pub fn part_ended() -> impl Future<Output = ()> + Send + Unpin + 'static {
    std::future::pending()
}
