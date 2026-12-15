//! The store: the vault, sealed at rest under the person's store key on this
//! device, and every operation on it guarded by the caller's identity.
//!
//! The store key comes from the device key, which only the device's daemon
//! (`tilo-runtime`) reads: the daemon seals and opens the vault for the store
//! and checks the proofs of callers the store cannot examine
//! ([`DeviceDaemon`]). Neither the device key nor anything derived from it
//! reaches this process. The daemon answers however the person signed in:
//! with a password, a fingerprint, or automatically. Nothing about the login
//! method reaches this module, and there is no prompt: while the daemon cannot
//! answer, the store stays locked and every operation says why.
//!
//! A vault that exists but cannot be opened (another device identity, or
//! damage) is never replaced: the store stays locked with the reason, and
//! the file is left as it is.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tilo_device_identity::branch::{Resealed, SealedStore, SigningKey};
use tilo_device_identity::login::daemon::{DeviceActions, DeviceRefusal};
use tilo_device_identity::login::{
    CHECK_CALLER_PROOF, MALFORMED_ASK, OPEN_VAULT, SEAL_VAULT, SEALED_BY_ANOTHER_KEY,
};
use zeroize::Zeroizing;

use crate::app::CallerId;
use crate::vault::{
    Access, AppRecord, Collection, Item, LOGIN_COLLECTION, Migration, Owner, SESSION_COLLECTION,
    SecretBytes, VAULT_VERSION, Vault,
};

const FLUSH_SECONDS: u64 = 300;
const MAX_LABEL: usize = 1024;
const MAX_ATTRIBUTES: usize = 64;
const MAX_ATTRIBUTE_TEXT: usize = 1024;
const MAX_SECRET: usize = 1 << 20;
const MAX_ITEMS: usize = 50_000;
const MAX_COLLECTIONS: usize = 256;
pub const SANDBOX_SECRET_LEN: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Locked {
    /// The device has no identity yet.
    #[error("the device identity is not available")]
    NoIdentity,
    /// The device's daemon, which seals and opens the vault, does not answer:
    /// its own words, naming where it was looked for.
    #[error("{0}")]
    NotRunning(String),
    #[error("the vault belongs to another device identity")]
    KeyChanged,
    #[error("the vault is damaged")]
    Corrupt,
    #[error("the vault cannot be read: {0}")]
    Unreadable(String),
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Locked(#[from] Locked),
    /// The caller was denied use of the store in Settings.
    #[error("access for this application was revoked")]
    Revoked,
    #[error("no such object")]
    NoSuchObject,
    #[error("invalid argument: {0}")]
    Invalid(&'static str),
    #[error("the vault could not be written: {0}")]
    Io(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// What the store asks of the device key, done where the key is: the vault
/// sealed and opened under the person's store key on this device, and a
/// caller's proof that it has the device identity checked. The store sees
/// what the key made, never the key.
pub trait KeySource: Send + Sync {
    /// `plain`, the vault, sealed under the person's store key on this device.
    ///
    /// # Errors
    ///
    /// Why the vault cannot be sealed now.
    fn seal(&self, plain: &[u8]) -> std::result::Result<Vec<u8>, Locked>;

    /// The vault `sealed` opened, as [`KeySource::seal`] sealed it.
    ///
    /// # Errors
    ///
    /// [`Locked::KeyChanged`] for a vault another device key sealed,
    /// [`Locked::Corrupt`] for a damaged one, or why it cannot be opened now.
    fn open(&self, sealed: &[u8]) -> std::result::Result<Zeroizing<Vec<u8>>, Locked>;

    /// Whether `proof` answers `challenge` for the bus name `caller` running
    /// `program`, as a process with the device identity answers it
    /// (`tilo_seal::secret_service::CallerKey`). A caller the store cannot
    /// examine is admitted on it ([`crate::app`]).
    ///
    /// # Errors
    ///
    /// Why the proof cannot be checked now.
    fn check_caller(
        &self,
        challenge: &[u8],
        caller: &str,
        program: &[u8],
        proof: &[u8],
    ) -> std::result::Result<bool, Locked>;
}

/// The device's daemon, which alone reads the device key: it seals and opens
/// this person's vault under their store key on this device, which the device
/// key, the person's salt and their account derive
/// (`tilo_seal::secret_service::store_key`), and checks callers' proofs.
pub struct DeviceDaemon {
    actions: DeviceActions,
    salt_path: PathBuf,
    account: String,
}

impl DeviceDaemon {
    /// `account` names the person (the numeric user id); `salt_path` is a
    /// file in the person's own data directory.
    #[must_use]
    pub fn new(actions: DeviceActions, salt_path: PathBuf, account: &str) -> Self {
        Self {
            actions,
            salt_path,
            account: account.to_owned(),
        }
    }

    /// The daemon's answer to the vault action `action` with `args` beside
    /// the person's salt and account: the hex field `field` of its result.
    fn vault_action(
        &self,
        action: &str,
        mut args: Value,
        field: &str,
        refused: impl Fn(DeviceRefusal) -> Locked,
    ) -> std::result::Result<Zeroizing<Vec<u8>>, Locked> {
        let salt = load_or_create_salt(&self.salt_path)
            .map_err(|error| Locked::Unreadable(format!("salt: {error}")))?;
        if let Some(fields) = args.as_object_mut() {
            fields.insert("salt".into(), hex::encode(&salt[..]).into());
            fields.insert("account".into(), self.account.clone().into());
        }
        // The person may be asked first, on their devices: the call is followed until they answer.
        let answer = self.actions.ask_followed(action, args).map_err(|refusal| {
            if refusal.not_running() {
                Locked::NotRunning(refusal.message)
            } else {
                refused(refusal)
            }
        })?;
        answer
            .get(field)
            .and_then(Value::as_str)
            .and_then(|text| hex::decode(text).ok())
            .map(Zeroizing::new)
            .ok_or_else(|| {
                Locked::Unreadable(format!("the device service answered no {field}: {answer}"))
            })
    }
}

impl KeySource for DeviceDaemon {
    fn seal(&self, plain: &[u8]) -> std::result::Result<Vec<u8>, Locked> {
        let plain = Zeroizing::new(hex::encode(plain));
        let sealed = self.vault_action(
            SEAL_VAULT,
            json!({ "plain": plain.as_str() }),
            "sealed",
            |refusal| Locked::Unreadable(refusal.message),
        )?;
        Ok(sealed.to_vec())
    }

    fn open(&self, sealed: &[u8]) -> std::result::Result<Zeroizing<Vec<u8>>, Locked> {
        self.vault_action(
            OPEN_VAULT,
            json!({ "sealed": hex::encode(sealed) }),
            "plain",
            |refusal| match refusal.code.as_str() {
                SEALED_BY_ANOTHER_KEY => Locked::KeyChanged,
                MALFORMED_ASK => Locked::Corrupt,
                _ => Locked::Unreadable(refusal.message),
            },
        )
    }

    fn check_caller(
        &self,
        challenge: &[u8],
        caller: &str,
        program: &[u8],
        proof: &[u8],
    ) -> std::result::Result<bool, Locked> {
        let answer = self
            .actions
            .ask(
                CHECK_CALLER_PROOF,
                json!({
                    "challenge": hex::encode(challenge),
                    "caller": caller,
                    "program": hex::encode(program),
                    "proof": hex::encode(proof),
                }),
            )
            .map_err(|refusal| {
                if refusal.not_running() {
                    Locked::NotRunning(refusal.message)
                } else {
                    Locked::Unreadable(refusal.message)
                }
            })?;
        answer
            .get("proven")
            .and_then(Value::as_bool)
            .ok_or_else(|| {
                Locked::Unreadable(format!("the device service answered no proven: {answer}"))
            })
    }
}

/// A person's vault when the machine's device key changes, as on a branched
/// machine ([`tilo_device_identity::branch`]): re-sealed from the store key the
/// old device key derives to the one the new key derives. The salt and the
/// account stay, so the store opens as before under the new identity.
///
/// The one place this crate is handed device keys: the branched machine's
/// boot runs it before the device's daemon starts, with the old and new keys
/// on standard input, and nothing here reads a key file.
pub struct DeviceVault {
    pub vault: PathBuf,
    pub salt: PathBuf,
    pub account: String,
}

impl DeviceVault {
    #[must_use]
    pub fn of_this_person(data_dir: &Path, uid: u32) -> Self {
        Self {
            vault: data_dir.join("vault.tseal"),
            salt: data_dir.join("salt"),
            account: uid.to_string(),
        }
    }
}

impl SealedStore for DeviceVault {
    fn name(&self) -> String {
        format!("Secret Service vault {}", self.vault.display())
    }

    fn reseal(
        &self,
        from: &[SigningKey],
        to: &SigningKey,
    ) -> std::result::Result<Resealed, String> {
        use tilo_seal::secret_service::{open_vault, seal_vault};
        let sealed = match std::fs::read(&self.vault) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Resealed::Absent),
            Err(error) => return Err(format!("{}: {error}", self.vault.display())),
        };
        let salt = match read_salt(&self.salt) {
            Ok(salt) => salt,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Resealed::Foreign);
            }
            Err(error) => return Err(format!("{}: {error}", self.salt.display())),
        };
        let account = self.account.as_bytes();
        let new = Zeroizing::new(to.to_bytes());
        if open_vault(new.as_ref(), &salt, account, &sealed).is_ok() {
            return Ok(Resealed::AlreadyNew);
        }
        for old in from {
            let old = Zeroizing::new(old.to_bytes());
            let Ok(plain) = open_vault(old.as_ref(), &salt, account, &sealed) else {
                continue;
            };
            let resealed = seal_vault(new.as_ref(), &salt, account, &plain)
                .map_err(|error| error.to_string())?;
            tilo_files::native::private::write_atomic(&self.vault, &resealed)
                .map_err(|error| format!("{}: {error}", self.vault.display()))?;
            return Ok(Resealed::Moved);
        }
        Ok(Resealed::Foreign)
    }
}

fn read_salt(path: &Path) -> io::Result<Zeroizing<[u8; 32]>> {
    use std::io::Read;
    let mut bytes = Zeroizing::new(Vec::with_capacity(32));
    tilo_files::native::private::read(path)?
        .take(33)
        .read_to_end(&mut bytes)?;
    let mut salt = Zeroizing::new([0_u8; 32]);
    if bytes.len() != salt.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the salt has the wrong length",
        ));
    }
    salt.copy_from_slice(&bytes);
    Ok(salt)
}

/// The person's salt: minted once, never replaced. A salt that exists but
/// is unreadable or malformed is an error, because a new one would orphan
/// the vault.
fn load_or_create_salt(path: &Path) -> io::Result<Zeroizing<[u8; 32]>> {
    let read = read_salt;
    match read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        existing => return existing,
    }
    tilo_files::native::private::directory(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let mut fresh = Zeroizing::new([0_u8; 32]);
    tilo_seal::fill_random(fresh.as_mut()).map_err(io::Error::other)?;
    tilo_files::native::private::create_atomic(path, fresh.as_ref())?;
    read(path)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ItemRef {
    pub collection: String,
    pub id: String,
}

/// What an item says about itself, never its secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemInfo {
    pub label: String,
    pub attributes: BTreeMap<String, String>,
    pub created: u64,
    pub modified: u64,
}

pub struct NewItem {
    pub label: String,
    pub attributes: BTreeMap<String, String>,
    pub secret: Vec<u8>,
    pub content_type: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo {
    pub id: CallerId,
    pub name: String,
    pub access: Access,
    pub first_seen: u64,
    pub last_used: u64,
    pub uses: u64,
    pub items: u32,
}

pub struct LegacyItem {
    pub label: String,
    pub attributes: BTreeMap<String, String>,
    pub secret: Vec<u8>,
    pub content_type: String,
    pub created: u64,
    pub modified: u64,
}

struct Open {
    vault: Vault,
    dirty: bool,
    now: u64,
}

#[derive(Default)]
struct Inner {
    open: Option<Open>,
}

pub struct Store {
    path: PathBuf,
    keys: Box<dyn KeySource>,
    inner: Mutex<Inner>,
}

impl Store {
    /// A store over the vault file `path`. Nothing is read until first use.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>, keys: Box<dyn KeySource>) -> Self {
        Self {
            path: path.into(),
            keys,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Whether `proof` answers `challenge` for `caller` running `program` as
    /// a process with the device identity ([`KeySource::check_caller`]).
    ///
    /// # Errors
    ///
    /// Why the proof cannot be checked now.
    pub fn check_caller(
        &self,
        challenge: &[u8],
        caller: &str,
        program: &[u8],
        proof: &[u8],
    ) -> std::result::Result<bool, Locked> {
        self.keys.check_caller(challenge, caller, program, proof)
    }

    /// A missing vault has no saved objects to publish. An inaccessible one
    /// still goes through the normal locked-store path.
    pub(crate) fn missing(&self) -> bool {
        self.inner
            .lock()
            .is_ok_and(|inner| inner.open.is_none() && matches!(self.path.try_exists(), Ok(false)))
    }

    pub fn locked(&self) -> Option<Locked> {
        self.with_open(|_| Ok(()))
            .err()
            .and_then(|error| match error {
                StoreError::Locked(locked) => Some(locked),
                _ => None,
            })
    }

    fn open_now(&self) -> std::result::Result<Open, Locked> {
        let now = now();
        let vault = match std::fs::read(&self.path) {
            Ok(bytes) => {
                let plain = self.keys.open(&bytes)?;
                let vault: Vault = postcard::from_bytes(&plain).map_err(|_| Locked::Corrupt)?;
                if vault.version != VAULT_VERSION {
                    return Err(Locked::Unreadable(format!(
                        "vault version {} is not supported",
                        vault.version
                    )));
                }
                vault
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let fresh = Vault::new(now);
                // A fresh vault is written on the first change, not now:
                // opening must not create state. It is sealed all the same,
                // so a store whose vault could not be kept says so now.
                self.keys
                    .seal(&Self::plain(&fresh).map_err(Locked::Unreadable)?)?;
                fresh
            }
            Err(error) => return Err(Locked::Unreadable(error.to_string())),
        };
        Ok(Open {
            vault,
            dirty: false,
            now,
        })
    }

    /// The bytes `vault` is kept as, before it is sealed.
    fn plain(vault: &Vault) -> std::result::Result<Zeroizing<Vec<u8>>, String> {
        postcard::to_allocvec(&vault.persistable())
            .map(Zeroizing::new)
            .map_err(|error| error.to_string())
    }

    /// Connecting clients can browse the service before they need a key.
    /// A fresh account has only the built-in collection metadata. Never put
    /// this temporary value into the open store or use it for secret access.
    fn metadata<R>(&self, read: impl FnOnce(&Vault) -> Result<R>) -> Result<R> {
        if self.missing() {
            return read(&Vault::new(now()));
        }
        self.with_open(|open| read(&open.vault))
    }

    fn with_open<R>(&self, work: impl FnOnce(&mut Open) -> Result<R>) -> Result<R> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| StoreError::Io("store lock poisoned".into()))?;
        if inner.open.is_none() {
            inner.open = Some(self.open_now()?);
        }
        let open = inner.open.as_mut().ok_or(Locked::NoIdentity)?;
        open.now = now();
        let result = work(open);
        if open.dirty {
            // A change that cannot be saved is reported, and stays pending
            // so the next operation tries again.
            self.commit(open)?;
            open.dirty = false;
        }
        drop(inner);
        result
    }

    fn commit(&self, open: &Open) -> Result<()> {
        let plain = Self::plain(&open.vault).map_err(StoreError::Io)?;
        let sealed = self.keys.seal(&plain)?;
        let parent = self
            .path
            .parent()
            .ok_or_else(|| StoreError::Io("no parent directory".into()))?;
        tilo_files::native::private::directory(parent)
            .map_err(|error| StoreError::Io(error.to_string()))?;
        tilo_files::native::private::write_atomic(&self.path, &sealed)
            .map_err(|error| StoreError::Io(error.to_string()))
    }

    /// Record `caller` in the log and refuse it if it was revoked.
    fn admit(open: &mut Open, caller: &CallerId) -> Result<()> {
        let now = open.now;
        let record = open.vault.apps.entry(caller.clone()).or_insert_with(|| {
            open.dirty = true;
            AppRecord {
                first_seen: now,
                last_used: now,
                uses: 0,
                access: Access::Allowed,
            }
        });
        if record.access == Access::Revoked {
            return Err(StoreError::Revoked);
        }
        record.uses = record.uses.saturating_add(1);
        if now.saturating_sub(record.last_used) >= FLUSH_SECONDS {
            open.dirty = true;
        }
        record.last_used = now;
        Ok(())
    }

    /// Every collection: its name and label.
    ///
    /// # Errors
    ///
    /// [`StoreError::Locked`] while locked.
    pub fn collections(&self) -> Result<Vec<(String, String)>> {
        self.metadata(|vault| {
            Ok(vault
                .collections
                .iter()
                .map(|(name, c)| (name.clone(), c.label.clone()))
                .collect())
        })
    }

    /// The collection an alias names, or the alias if it is a collection.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchObject`] if neither exists.
    pub fn read_alias(&self, alias: &str) -> Result<String> {
        self.metadata(|vault| {
            let name = vault.resolve(alias);
            vault
                .collections
                .contains_key(name)
                .then(|| name.to_owned())
                .ok_or(StoreError::NoSuchObject)
        })
    }

    /// Point `alias` at `collection`.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchObject`] for an unknown collection;
    /// [`StoreError::Invalid`] for a bad alias.
    pub fn set_alias(&self, caller: &CallerId, alias: &str, collection: &str) -> Result<()> {
        valid_name(alias)?;
        self.with_open(|open| {
            Self::admit(open, caller)?;
            if !open.vault.collections.contains_key(collection) {
                return Err(StoreError::NoSuchObject);
            }
            open.vault
                .aliases
                .insert(alias.to_owned(), collection.to_owned());
            open.dirty = true;
            Ok(())
        })
    }

    /// Create a collection with `label` and optionally an alias.
    ///
    /// # Errors
    ///
    /// [`StoreError::Invalid`] for an over-long label or too many
    /// collections.
    pub fn create_collection(
        &self,
        caller: &CallerId,
        label: &str,
        alias: Option<&str>,
    ) -> Result<String> {
        if label.len() > MAX_LABEL {
            return Err(StoreError::Invalid("label too long"));
        }
        if let Some(alias) = alias.filter(|alias| !alias.is_empty()) {
            valid_name(alias)?;
        }
        self.with_open(|open| {
            Self::admit(open, caller)?;
            if let Some(existing) = alias.and_then(|alias| open.vault.aliases.get(alias)) {
                return Ok(existing.clone());
            }
            if open.vault.collections.len() >= MAX_COLLECTIONS {
                return Err(StoreError::Invalid("too many collections"));
            }
            let name = random_id()?;
            open.vault.collections.insert(
                name.clone(),
                Collection {
                    label: label.to_owned(),
                    created: open.now,
                    modified: open.now,
                    transient: false,
                    items: BTreeMap::new(),
                },
            );
            if let Some(alias) = alias.filter(|alias| !alias.is_empty()) {
                open.vault.aliases.insert(alias.to_owned(), name.clone());
            }
            open.dirty = true;
            Ok(name)
        })
    }

    /// Delete a collection the caller can see every item of. The login and
    /// session collections cannot be deleted.
    ///
    /// # Errors
    ///
    /// [`StoreError::Invalid`] for a built-in collection or one holding
    /// items the caller may not see.
    pub fn delete_collection(&self, caller: &CallerId, name: &str) -> Result<()> {
        if name == LOGIN_COLLECTION || name == SESSION_COLLECTION {
            return Err(StoreError::Invalid(
                "built-in collections cannot be deleted",
            ));
        }
        self.with_open(|open| {
            Self::admit(open, caller)?;
            let collection = open
                .vault
                .collections
                .get(name)
                .ok_or(StoreError::NoSuchObject)?;
            if collection
                .items
                .values()
                .any(|item| !item.owner.admits(caller))
            {
                return Err(StoreError::Invalid(
                    "the collection holds items of other applications",
                ));
            }
            open.vault.collections.remove(name);
            open.vault.aliases.retain(|_, target| target != name);
            open.dirty = true;
            Ok(())
        })
    }

    /// The items every attribute of `query` matches, among those `caller`
    /// may see, in `collection` or in all of them.
    ///
    /// # Errors
    ///
    /// [`StoreError::Locked`] or [`StoreError::Revoked`].
    pub fn search(
        &self,
        caller: &CallerId,
        collection: Option<&str>,
        query: &BTreeMap<String, String>,
    ) -> Result<Vec<ItemRef>> {
        self.with_open(|open| {
            Self::admit(open, caller)?;
            let wanted = collection.map(|name| open.vault.resolve(name).to_owned());
            let mut found = Vec::new();
            for (name, collection) in &open.vault.collections {
                if wanted.as_ref().is_some_and(|wanted| wanted != name) {
                    continue;
                }
                for (id, item) in &collection.items {
                    let matches = query
                        .iter()
                        .all(|(key, value)| item.attributes.get(key) == Some(value));
                    if matches && item.owner.admits(caller) {
                        found.push(ItemRef {
                            collection: name.clone(),
                            id: id.clone(),
                        });
                    }
                }
            }
            Ok(found)
        })
    }

    /// Store an item, replacing the caller's visible item with the same
    /// attributes when `replace` is set.
    ///
    /// # Errors
    ///
    /// [`StoreError::Invalid`] for oversized input.
    pub fn create_item(
        &self,
        caller: &CallerId,
        collection: &str,
        new: NewItem,
        replace: bool,
    ) -> Result<ItemRef> {
        check_item(&new.label, &new.attributes, new.secret.len())?;
        self.with_open(|open| {
            Self::admit(open, caller)?;
            let name = open.vault.resolve(collection).to_owned();
            let now = open.now;
            let target = open
                .vault
                .collections
                .get_mut(&name)
                .ok_or(StoreError::NoSuchObject)?;
            let existing = replace
                .then(|| {
                    target
                        .items
                        .iter()
                        .find(|(_, item)| {
                            item.owner.admits(caller) && item.attributes == new.attributes
                        })
                        .map(|(id, _)| id.clone())
                })
                .flatten();
            let id = if let Some(id) = existing {
                id
            } else {
                if target.items.len() >= MAX_ITEMS {
                    return Err(StoreError::Invalid("too many items"));
                }
                random_id()?
            };
            let created = target.items.get(&id).map_or(now, |item| item.created);
            target.items.insert(
                id.clone(),
                Item {
                    label: new.label,
                    attributes: new.attributes,
                    secret: SecretBytes::new(new.secret),
                    content_type: new.content_type,
                    created,
                    modified: now,
                    owner: Owner::App(caller.clone()),
                },
            );
            target.modified = now;
            open.dirty = !target.transient || open.dirty;
            Ok(ItemRef {
                collection: name,
                id,
            })
        })
    }

    /// The secret and content type of an item `caller` may see.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchObject`] for an item that does not exist or that
    /// the caller may not see (the two are not told apart).
    pub fn read_secret(&self, caller: &CallerId, item: &ItemRef) -> Result<(SecretBytes, String)> {
        self.with_open(|open| {
            Self::admit(open, caller)?;
            let found = visible(&open.vault, caller, item)?;
            Ok((found.secret.clone(), found.content_type.clone()))
        })
    }

    /// Replace an item's secret.
    ///
    /// # Errors
    ///
    /// As [`Store::read_secret`].
    pub fn write_secret(
        &self,
        caller: &CallerId,
        item: &ItemRef,
        secret: Vec<u8>,
        content_type: String,
    ) -> Result<()> {
        if secret.len() > MAX_SECRET {
            return Err(StoreError::Invalid("secret too long"));
        }
        self.with_open(|open| {
            Self::admit(open, caller)?;
            visible(&open.vault, caller, item)?;
            let now = open.now;
            let transient = open
                .vault
                .collections
                .get(&item.collection)
                .is_some_and(|c| c.transient);
            let found = open
                .vault
                .collections
                .get_mut(&item.collection)
                .and_then(|c| c.items.get_mut(&item.id))
                .ok_or(StoreError::NoSuchObject)?;
            found.secret = SecretBytes::new(secret);
            found.content_type = content_type;
            found.modified = now;
            found.owner = Owner::App(caller.clone());
            open.dirty = open.dirty || !transient;
            Ok(())
        })
    }

    /// Delete an item the caller may see.
    ///
    /// # Errors
    ///
    /// As [`Store::read_secret`].
    pub fn delete_item(&self, caller: &CallerId, item: &ItemRef) -> Result<()> {
        self.with_open(|open| {
            Self::admit(open, caller)?;
            visible(&open.vault, caller, item)?;
            let transient = open
                .vault
                .collections
                .get(&item.collection)
                .is_some_and(|c| c.transient);
            if let Some(collection) = open.vault.collections.get_mut(&item.collection) {
                collection.items.remove(&item.id);
            }
            open.dirty = open.dirty || !transient;
            Ok(())
        })
    }

    /// What an item says about itself, to a caller who may see it.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchObject`] for an item that does not exist or that
    /// the caller may not see (the two are not told apart);
    /// [`StoreError::Revoked`] for a revoked caller.
    pub fn item_info(&self, caller: &CallerId, item: &ItemRef) -> Result<ItemInfo> {
        self.with_open(|open| {
            Self::admit(open, caller)?;
            let found = visible(&open.vault, caller, item)?;
            Ok(ItemInfo {
                label: found.label.clone(),
                attributes: found.attributes.clone(),
                created: found.created,
                modified: found.modified,
            })
        })
    }

    /// Every item's place, for registering their D-Bus objects. Names no
    /// caller and returns no content.
    ///
    /// # Errors
    ///
    /// [`StoreError::Locked`] while locked.
    pub fn refs(&self) -> Result<Vec<ItemRef>> {
        self.metadata(|vault| {
            Ok(vault
                .collections
                .iter()
                .flat_map(|(name, collection)| {
                    collection.items.keys().map(|id| ItemRef {
                        collection: name.clone(),
                        id: id.clone(),
                    })
                })
                .collect())
        })
    }

    /// A collection's label and times.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchObject`].
    pub fn collection_info(&self, name: &str) -> Result<(String, u64, u64)> {
        self.metadata(|vault| {
            let found = vault
                .collections
                .get(vault.resolve(name))
                .ok_or(StoreError::NoSuchObject)?;
            Ok((found.label.clone(), found.created, found.modified))
        })
    }

    /// Every identity that used the store.
    ///
    /// # Errors
    ///
    /// [`StoreError::Locked`] while locked.
    pub fn apps(&self) -> Result<Vec<AppInfo>> {
        self.metadata(|vault| {
            Ok(vault
                .apps
                .iter()
                .map(|(id, record)| AppInfo {
                    id: id.clone(),
                    name: id.display_name(),
                    access: record.access,
                    first_seen: record.first_seen,
                    last_used: record.last_used,
                    uses: record.uses,
                    items: vault
                        .collections
                        .values()
                        .flat_map(|c| c.items.values())
                        .filter(|item| item.owner == Owner::App(id.clone()))
                        .count()
                        .try_into()
                        .unwrap_or(u32::MAX),
                })
                .collect())
        })
    }

    /// Allow or revoke an identity. A revoked identity sees nothing and
    /// stores nothing; its items stay until it is forgotten.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchObject`] for an identity the log lacks.
    pub fn set_access(&self, id: &CallerId, access: Access) -> Result<()> {
        self.with_open(|open| {
            open.vault
                .apps
                .get_mut(id)
                .ok_or(StoreError::NoSuchObject)?
                .access = access;
            open.dirty = true;
            Ok(())
        })
    }

    /// Remove an identity: its log row, its items and its portal secret.
    /// The identity is recorded afresh if it asks again.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchObject`] for an identity the log lacks.
    pub fn forget_app(&self, id: &CallerId) -> Result<()> {
        self.with_open(|open| {
            open.vault.apps.remove(id).ok_or(StoreError::NoSuchObject)?;
            let owner = Owner::App(id.clone());
            for collection in open.vault.collections.values_mut() {
                collection.items.retain(|_, item| item.owner != owner);
            }
            if let Some(package) = id.as_str().strip_prefix("sandbox:") {
                open.vault.sandbox_secrets.remove(package);
            }
            open.dirty = true;
            Ok(())
        })
    }

    /// The master secret of a sandboxed app, minted on first use. `app` is
    /// the package id the desktop vouched for; the caller of the portal is
    /// recorded as `sandbox:<app>` and may be revoked like any other.
    ///
    /// # Errors
    ///
    /// [`StoreError::Revoked`] for a revoked app, [`StoreError::Invalid`]
    /// for a malformed package id.
    pub fn sandbox_secret(&self, app: &str) -> Result<Zeroizing<[u8; SANDBOX_SECRET_LEN]>> {
        let id = CallerId::sandbox(app).ok_or(StoreError::Invalid("application id"))?;
        if app.is_empty() || app.len() > 255 || app.contains('/') {
            return Err(StoreError::Invalid("application id"));
        }
        self.with_open(|open| {
            Self::admit(open, &id)?;
            let mut out = Zeroizing::new([0_u8; SANDBOX_SECRET_LEN]);
            if let Some(existing) = open.vault.sandbox_secrets.get(app)
                && existing.expose().len() == SANDBOX_SECRET_LEN
            {
                out.copy_from_slice(existing.expose());
                return Ok(out);
            }
            tilo_seal::fill_random(out.as_mut())
                .map_err(|error| StoreError::Io(error.to_string()))?;
            open.vault
                .sandbox_secrets
                .insert(app.to_owned(), SecretBytes::new(out.to_vec()));
            open.dirty = true;
            Ok(out)
        })
    }

    /// What the import of an older keyring did, if it ran.
    ///
    /// # Errors
    ///
    /// [`StoreError::Locked`] while locked.
    pub fn migration(&self) -> Result<Option<Migration>> {
        self.with_open(|open| Ok(open.vault.migration.clone()))
    }

    /// Import `items` once and record that `source` is done.
    ///
    /// Idempotent: a vault that already records a migration is left alone
    /// and `0` is returned; an item whose label and attributes match one
    /// imported before updates it instead of adding a second.
    ///
    /// # Errors
    ///
    /// [`StoreError::Invalid`] for oversized items.
    pub fn import(&self, source: &str, items: Vec<LegacyItem>) -> Result<u32> {
        for item in &items {
            check_item(&item.label, &item.attributes, item.secret.len())?;
        }
        self.with_open(|open| {
            if open.vault.migration.is_some() {
                return Ok(0);
            }
            let now = open.now;
            let login = open
                .vault
                .collections
                .get_mut(LOGIN_COLLECTION)
                .ok_or(StoreError::NoSuchObject)?;
            let mut imported = 0_u32;
            for legacy in items {
                let duplicate = login.items.iter().find_map(|(id, item)| {
                    (item.owner == Owner::Imported
                        && item.attributes == legacy.attributes
                        && item.label == legacy.label)
                        .then(|| id.clone())
                });
                let id = match duplicate {
                    Some(id) => id,
                    None => random_id()?,
                };
                login.items.insert(
                    id,
                    Item {
                        label: legacy.label,
                        attributes: legacy.attributes,
                        secret: SecretBytes::new(legacy.secret),
                        content_type: legacy.content_type,
                        created: legacy.created,
                        modified: legacy.modified,
                        owner: Owner::Imported,
                    },
                );
                imported = imported.saturating_add(1);
            }
            login.modified = now;
            open.vault.migration = Some(Migration {
                source: source.to_owned(),
                at: now,
                imported,
            });
            open.dirty = true;
            Ok(imported)
        })
    }
}

fn visible<'a>(vault: &'a Vault, caller: &CallerId, item: &ItemRef) -> Result<&'a Item> {
    vault
        .collections
        .get(&item.collection)
        .and_then(|c| c.items.get(&item.id))
        .filter(|found| found.owner.admits(caller))
        .ok_or(StoreError::NoSuchObject)
}

fn valid_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ok.then_some(()).ok_or(StoreError::Invalid("name"))
}

fn check_item(label: &str, attributes: &BTreeMap<String, String>, secret_len: usize) -> Result<()> {
    if label.len() > MAX_LABEL {
        return Err(StoreError::Invalid("label too long"));
    }
    if secret_len > MAX_SECRET {
        return Err(StoreError::Invalid("secret too long"));
    }
    if attributes.len() > MAX_ATTRIBUTES
        || attributes
            .iter()
            .any(|(k, v)| k.len() > MAX_ATTRIBUTE_TEXT || v.len() > MAX_ATTRIBUTE_TEXT)
    {
        return Err(StoreError::Invalid("attributes too large"));
    }
    Ok(())
}

/// 128 random bits as 32 hex digits.
fn random_id() -> Result<String> {
    let mut bytes = [0_u8; 16];
    tilo_seal::fill_random(&mut bytes).map_err(|error| StoreError::Io(error.to_string()))?;
    Ok(hex::encode(bytes))
}

#[cfg(test)]
mod tests;
