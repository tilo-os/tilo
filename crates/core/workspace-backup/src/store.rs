//! Where a backup is kept, as a backup needs it: folders of objects, each object written whole
//! and read whole. A storage account the workspace connects gives one, and so does an in-memory
//! place in tests.

use std::fmt;

/// An object or a folder on the store.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Object {
    /// What the store names it by; only the store reads it.
    pub id: String,
    pub name: String,
    pub folder: bool,
    /// Its bytes; a folder's is 0.
    pub size: u64,
    /// Which version of it this is: a replace of another version is refused.
    pub revision: String,
}

/// Why the store did not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// Nothing is there.
    NotFound,
    /// Something of that name is there already.
    Exists,
    /// It changed since it was looked at.
    Changed,
    /// The store refused or could not be reached, in its own words.
    Refused(String),
    /// The drive it is on is not plugged in where it was asked.
    Unplugged,
    /// Nothing answered for the store: the side that opens it is not there now, in its words.
    Unanswered(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("it is not there"),
            Self::Exists => f.write_str("something of that name is there already"),
            Self::Changed => f.write_str("it changed meanwhile"),
            Self::Unplugged => f.write_str("the drive is not plugged in here"),
            Self::Refused(why) | Self::Unanswered(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for StoreError {}

pub type StoreResult<T> = std::result::Result<T, StoreError>;

/// A place that keeps backups.
pub trait Store: Send + Sync {
    /// The id of its topmost folder.
    fn root(&self) -> String;

    /// What the folder `folder` holds.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when there is no such folder.
    fn list(&self, folder: &str) -> StoreResult<Vec<Object>>;

    /// A new folder `name` in `parent`.
    ///
    /// # Errors
    /// [`StoreError::Exists`] when something of that name is there.
    fn make_folder(&self, parent: &str, name: &str) -> StoreResult<Object>;

    /// Keep `bytes` as a new object `name` in `parent`.
    ///
    /// # Errors
    /// [`StoreError::Exists`] when something of that name is there.
    fn create(&self, parent: &str, name: &str, bytes: &[u8]) -> StoreResult<()>;

    /// Keep `bytes` in place of the object `object`, as long as it is still that version.
    ///
    /// # Errors
    /// [`StoreError::Changed`] when it is another version by now.
    fn replace(&self, object: &Object, bytes: &[u8]) -> StoreResult<()>;

    /// The bytes of `object`, at most `most` of them.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when it is gone.
    fn read(&self, object: &Object, most: u64) -> StoreResult<Vec<u8>>;

    /// Remove `object`, with everything in it when it is a folder.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when it is gone already.
    fn remove(&self, object: &Object) -> StoreResult<()>;
}
