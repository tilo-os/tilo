//! This device's indexes of what the person's files say, as search reads them
//! ([`tilo_session_search::indexes`]).

/// This device's indexes, read from its disk.
mod disk;
pub use disk::SessionIndexes;
