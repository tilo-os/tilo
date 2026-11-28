//! The folder a backup is kept in, on whatever place holds it: its objects by name, put, read
//! and removed through the provider interface.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::sync::Arc;

use cloud_source::{CloudSource, Item, ItemId, UploadTarget};

use crate::{Error, Result};

/// The most a single object of a backup holds: a chunk at its largest, sealed, or a run's
/// summary.
const MAX_OBJECT: u64 = 64 * 1024 * 1024;

/// One folder on the place.
#[derive(Clone)]
pub struct Folder {
    source: Arc<dyn CloudSource>,
    id: ItemId,
}

impl Folder {
    pub fn new(source: Arc<dyn CloudSource>, id: ItemId) -> Self {
        Self { source, id }
    }

    pub fn source(&self) -> Arc<dyn CloudSource> {
        Arc::clone(&self.source)
    }

    /// The folder, by its id on the place.
    pub fn id(&self) -> ItemId {
        self.id.clone()
    }

    /// The objects and folders it holds, by name.
    pub fn list(&self) -> Result<BTreeMap<String, Item>> {
        let items = self
            .source
            .list(&self.id)
            .map_err(place("listing a folder"))?;
        Ok(items
            .into_iter()
            .map(|item| (item.name.clone(), item))
            .collect())
    }

    /// The folder named `name` in this one, made when it is not there yet.
    pub fn child(&self, name: &str) -> Result<Self> {
        if let Some(item) = self.list()?.remove(name) {
            if !item.is_folder() {
                return Err(Error::Format(format!("{name} is a file, not a folder")));
            }
            return Ok(Self::new(Arc::clone(&self.source), item.id));
        }
        match self.source.create_folder(&self.id, name) {
            Ok(item) => Ok(Self::new(Arc::clone(&self.source), item.id)),
            // Made meanwhile by another run: the one there is the one.
            Err(cloud_source::Error::AlreadyExists) => self
                .list()?
                .remove(name)
                .map(|item| Self::new(Arc::clone(&self.source), item.id))
                .ok_or_else(|| Error::Format(format!("{name} vanished as it was made"))),
            Err(error) => Err(place("making a folder")(error)),
        }
    }

    /// The folder named `name` in this one, if there is one.
    pub fn existing_child(&self, name: &str) -> Result<Option<Self>> {
        Ok(self
            .list()?
            .remove(name)
            .filter(Item::is_folder)
            .map(|item| Self::new(Arc::clone(&self.source), item.id)))
    }

    /// Keep `bytes` as a new object `name`. An object of that name already there is left as
    /// it is: names are content addresses, or once-only names of runs.
    pub fn put_new(&self, name: &str, bytes: Vec<u8>) -> Result<()> {
        let target = UploadTarget::Create {
            parent: self.id.clone(),
            name: name.to_owned(),
        };
        match self.upload(target, bytes) {
            Ok(_) | Err(cloud_source::Error::AlreadyExists) => Ok(()),
            Err(error) => Err(place("sending a piece of the backup")(error)),
        }
    }

    /// Keep `bytes` as the object `name`, in place of the one there.
    pub fn put(&self, name: &str, bytes: Vec<u8>) -> Result<()> {
        let target = match self.list()?.remove(name) {
            Some(item) => UploadTarget::Replace {
                id: item.id,
                expect: item.revision,
            },
            None => UploadTarget::Create {
                parent: self.id.clone(),
                name: name.to_owned(),
            },
        };
        self.upload(target, bytes)
            .map(drop)
            .map_err(place("writing the backup's description"))
    }

    fn upload(&self, target: UploadTarget, bytes: Vec<u8>) -> cloud_source::Result<Item> {
        let bytes = Arc::new(bytes);
        let len = bytes.len() as u64;
        cloud_source::upload(self.source.as_ref(), target, len, |offset| {
            Ok(Box::new(Shared {
                bytes: Arc::clone(&bytes),
                at: usize::try_from(offset).unwrap_or(usize::MAX),
            }))
        })
    }

    /// The bytes of the object `item`.
    pub fn read(&self, item: &Item) -> Result<Vec<u8>> {
        let download = self
            .source
            .read(&item.id, None, None)
            .map_err(place("reading a piece of the backup"))?;
        let mut bytes = Vec::new();
        download
            .body
            .take(MAX_OBJECT.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| place("reading a piece of the backup")(error.into()))?;
        if bytes.len() as u64 > MAX_OBJECT {
            return Err(Error::Format(format!("{} is too large", item.name)));
        }
        Ok(bytes)
    }

    /// Remove the object `item`; one gone already is gone.
    pub fn remove(&self, item: &Item) -> Result<()> {
        match self.source.delete(&item.id, None) {
            Ok(()) | Err(cloud_source::Error::NotFound) => Ok(()),
            Err(error) => Err(place("removing a piece of the backup")(error)),
        }
    }
}

/// An object's bytes, read from `at` on, shared by every slice of its upload.
struct Shared {
    bytes: Arc<Vec<u8>>,
    at: usize,
}

impl std::io::Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let rest = self.bytes.get(self.at..).unwrap_or_default();
        let n = rest.len().min(buf.len());
        if let (Some(to), Some(from)) = (buf.get_mut(..n), rest.get(..n)) {
            to.copy_from_slice(from);
        }
        self.at = self.at.saturating_add(n);
        Ok(n)
    }
}

pub fn place(doing: &'static str) -> impl FnOnce(cloud_source::Error) -> Error {
    move |error| Error::Place { doing, error }
}
