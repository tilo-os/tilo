//! A connected storage account as a place that keeps workspace backups: each object of a backup
//! written whole through the account's uploads and read whole.

use std::io::Read as _;
use std::sync::Arc;

use cloud_source::{CloudSource, Error, Item, ItemId, Revision, UploadTarget};
use tilo_workspace_backup::{Object, Store, StoreError, StoreResult};

/// The account `source`, keeping backups.
pub struct AccountStore(pub Arc<dyn CloudSource>);

fn object(item: Item) -> Object {
    Object {
        folder: item.is_folder(),
        size: item.size.unwrap_or(0),
        revision: item.revision.map(|revision| revision.0).unwrap_or_default(),
        name: item.name,
        id: item.id.0,
    }
}

fn refused(error: Error) -> StoreError {
    match error {
        Error::NotFound => StoreError::NotFound,
        Error::AlreadyExists => StoreError::Exists,
        Error::Conflict { .. } => StoreError::Changed,
        other => StoreError::Refused(other.to_string()),
    }
}

impl AccountStore {
    fn upload(&self, target: UploadTarget, bytes: &[u8]) -> StoreResult<()> {
        let bytes: Arc<[u8]> = Arc::from(bytes);
        let len = bytes.len() as u64;
        cloud_source::upload(self.0.as_ref(), target, len, |offset| {
            let at = usize::try_from(offset).unwrap_or(usize::MAX);
            Ok(Box::new(Shared {
                bytes: Arc::clone(&bytes),
                at,
            }))
        })
        .map(drop)
        .map_err(refused)
    }
}

impl Store for AccountStore {
    fn root(&self) -> String {
        self.0.root().0
    }

    fn list(&self, folder: &str) -> StoreResult<Vec<Object>> {
        let items = self.0.list(&ItemId::new(folder)).map_err(refused)?;
        Ok(items.into_iter().map(object).collect())
    }

    fn make_folder(&self, parent: &str, name: &str) -> StoreResult<Object> {
        self.0
            .create_folder(&ItemId::new(parent), name)
            .map(object)
            .map_err(refused)
    }

    fn create(&self, parent: &str, name: &str, bytes: &[u8]) -> StoreResult<()> {
        let target = UploadTarget::Create {
            parent: ItemId::new(parent),
            name: name.to_owned(),
        };
        self.upload(target, bytes)
    }

    fn replace(&self, object: &Object, bytes: &[u8]) -> StoreResult<()> {
        let target = UploadTarget::Replace {
            id: ItemId::new(object.id.as_str()),
            expect: (!object.revision.is_empty()).then(|| Revision::new(object.revision.as_str())),
        };
        self.upload(target, bytes)
    }

    fn read(&self, object: &Object, most: u64) -> StoreResult<Vec<u8>> {
        let download = self
            .0
            .read(&ItemId::new(object.id.as_str()), None, None)
            .map_err(refused)?;
        let mut bytes = Vec::new();
        download
            .body
            .take(most)
            .read_to_end(&mut bytes)
            .map_err(|error| refused(error.into()))?;
        Ok(bytes)
    }

    fn remove(&self, object: &Object) -> StoreResult<()> {
        self.0
            .delete(&ItemId::new(object.id.as_str()), None)
            .map_err(refused)
    }
}

/// An object's bytes, read from `at` on, shared by every slice of its upload.
struct Shared {
    bytes: Arc<[u8]>,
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
