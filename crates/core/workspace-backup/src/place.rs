//! The folder a backup is kept in, on whatever store holds it: its objects by name, put, read
//! and removed.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::store::{Object, Store, StoreError};
use crate::{Error, Result};

/// The most a single object of a backup holds: a chunk at its largest, sealed, or a run's
/// summary.
pub(crate) const MAX_OBJECT: u64 = 64 * 1024 * 1024;

/// One folder on the store.
#[derive(Clone)]
pub struct Folder {
    store: Arc<dyn Store>,
    id: String,
}

impl Folder {
    pub fn new(store: Arc<dyn Store>, id: String) -> Self {
        Self { store, id }
    }

    /// The topmost folder of `store`.
    pub fn root(store: &Arc<dyn Store>) -> Self {
        Self::new(Arc::clone(store), store.root())
    }

    pub fn store(&self) -> Arc<dyn Store> {
        Arc::clone(&self.store)
    }

    /// The folder, by its id on the store.
    pub fn id(&self) -> String {
        self.id.clone()
    }

    /// The objects and folders it holds, by name.
    pub fn list(&self) -> Result<BTreeMap<String, Object>> {
        let objects = self
            .store
            .list(&self.id)
            .map_err(place("listing a folder"))?;
        Ok(objects
            .into_iter()
            .map(|object| (object.name.clone(), object))
            .collect())
    }

    /// The folder named `name` in this one, made when it is not there yet.
    pub fn child(&self, name: &str) -> Result<Self> {
        if let Some(object) = self.list()?.remove(name) {
            if !object.folder {
                return Err(Error::Format(format!("{name} is a file, not a folder")));
            }
            return Ok(Self::new(Arc::clone(&self.store), object.id));
        }
        match self.store.make_folder(&self.id, name) {
            Ok(object) => Ok(Self::new(Arc::clone(&self.store), object.id)),
            // Made meanwhile by another run: the one there is the one.
            Err(StoreError::Exists) => self
                .list()?
                .remove(name)
                .map(|object| Self::new(Arc::clone(&self.store), object.id))
                .ok_or_else(|| Error::Format(format!("{name} vanished as it was made"))),
            Err(error) => Err(place("making a folder")(error)),
        }
    }

    /// The folder `path` (`/` between its parts) under this one, made where it is missing.
    pub fn descend(&self, path: &str) -> Result<Self> {
        let mut folder = self.clone();
        for part in path.split('/').filter(|part| !part.is_empty()) {
            folder = folder.child(part)?;
        }
        Ok(folder)
    }

    /// The folder named `name` in this one, if there is one.
    pub fn existing_child(&self, name: &str) -> Result<Option<Self>> {
        Ok(self
            .list()?
            .remove(name)
            .filter(|object| object.folder)
            .map(|object| Self::new(Arc::clone(&self.store), object.id)))
    }

    /// Keep `bytes` as a new object `name`. An object of that name already there is left as
    /// it is: names are content addresses, or once-only names of runs.
    pub fn put_new(&self, name: &str, bytes: &[u8]) -> Result<()> {
        match self.store.create(&self.id, name, bytes) {
            Ok(()) | Err(StoreError::Exists) => Ok(()),
            Err(error) => Err(place("sending a piece of the backup")(error)),
        }
    }

    /// Keep `bytes` as the object `name`, in place of the one there.
    pub fn put(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let done = match self.list()?.remove(name) {
            Some(object) => self.store.replace(&object, bytes),
            None => self.store.create(&self.id, name, bytes),
        };
        done.map_err(place("writing the backup's description"))
    }

    /// The bytes of the object `object`.
    pub fn read(&self, object: &Object) -> Result<Vec<u8>> {
        let bytes = self
            .store
            .read(object, MAX_OBJECT.saturating_add(1))
            .map_err(place("reading a piece of the backup"))?;
        if bytes.len() as u64 > MAX_OBJECT {
            return Err(Error::Format(format!("{} is too large", object.name)));
        }
        Ok(bytes)
    }

    /// Remove the object `object`; one gone already is gone.
    pub fn remove(&self, object: &Object) -> Result<()> {
        match self.store.remove(object) {
            Ok(()) | Err(StoreError::NotFound) => Ok(()),
            Err(error) => Err(place("removing a piece of the backup")(error)),
        }
    }
}

pub fn place(doing: &'static str) -> impl FnOnce(StoreError) -> Error {
    move |error| Error::Place { doing, error }
}
