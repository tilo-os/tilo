//! A backup kept on a disk: a folder on a computer, or a drive plugged into one.
//!
//! [`Disk`] is the store over one folder of the file system. Whose folder it is decides who opens
//! it: a device's daemon may run as an account that never reads a person's files or their drives,
//! so the person's own session carries the work on the disk out and the daemon asks it, one step
//! at a time ([`remote`]).

use std::fs;
use std::io::{self, Read as _, Seek as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use crate::store::{Object, Store, StoreError, StoreResult};

/// Tells the objects being written at once apart.
static PARTS: AtomicU64 = AtomicU64::new(0);

/// What an object being written is called until it is whole.
const PART: &str = ".tilo-part-";

/// One folder of the file system, holding a backup: its objects by their path in it (`""` is the
/// folder itself, `a/b` the object `b` in its folder `a`).
#[derive(Clone, Debug)]
pub struct Disk {
    root: PathBuf,
}

fn io_error(error: &io::Error) -> StoreError {
    match error.kind() {
        io::ErrorKind::NotFound => StoreError::NotFound,
        io::ErrorKind::AlreadyExists => StoreError::Exists,
        _ => StoreError::Refused(error.to_string()),
    }
}

/// What tells two versions of an object apart: its length and when it was written.
fn revision(metadata: &fs::Metadata) -> String {
    let at = metadata
        .modified()
        .ok()
        .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |at| at.as_nanos());
    format!("{}-{at}", metadata.len())
}

fn join(parent: &str, name: &str) -> StoreResult<String> {
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return Err(StoreError::Refused(format!("{name:?} is not a name")));
    }
    Ok(if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    })
}

impl Disk {
    /// The folder `root`, which is there already.
    ///
    /// # Errors
    /// It is not there, or it is not a folder.
    pub fn new(root: impl Into<PathBuf>) -> StoreResult<Self> {
        let root = root.into();
        let metadata = fs::metadata(&root).map_err(|error| io_error(&error))?;
        if !metadata.is_dir() {
            return Err(StoreError::Refused(format!(
                "{} is not a folder",
                root.display()
            )));
        }
        Ok(Self { root })
    }

    /// Where an object stands: never outside the folder.
    fn path(&self, id: &str) -> StoreResult<PathBuf> {
        let relative = Path::new(id);
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(StoreError::Refused(format!("{id:?} is outside the folder")));
        }
        Ok(self.root.join(relative))
    }

    fn object(id: &str, metadata: &fs::Metadata) -> Object {
        Object {
            id: id.to_owned(),
            name: id.rsplit('/').next().unwrap_or(id).to_owned(),
            folder: metadata.is_dir(),
            size: if metadata.is_dir() { 0 } else { metadata.len() },
            revision: revision(metadata),
        }
    }

    /// At most `len` bytes of the object `id` from `at` on, and how long it is.
    ///
    /// # Errors
    /// It is not there or could not be read.
    pub fn read_at(&self, id: &str, at: u64, len: u64) -> StoreResult<(Vec<u8>, u64)> {
        let mut file = fs::File::open(self.path(id)?).map_err(|error| io_error(&error))?;
        let total = file.metadata().map_err(|error| io_error(&error))?.len();
        file.seek(io::SeekFrom::Start(at.min(total)))
            .map_err(|error| io_error(&error))?;
        let mut bytes = Vec::new();
        file.take(len)
            .read_to_end(&mut bytes)
            .map_err(|error| io_error(&error))?;
        Ok((bytes, total))
    }

    /// Write `bytes` beside `path` and rename them into it once whole, so a run that stops
    /// part-way leaves no object that seems complete; `fresh` refuses an object already there.
    fn write(path: &Path, bytes: &[u8], fresh: bool) -> StoreResult<()> {
        let folder = path.parent().ok_or(StoreError::NotFound)?;
        let part = folder.join(format!(
            "{PART}{}-{}",
            std::process::id(),
            PARTS.fetch_add(1, Ordering::Relaxed)
        ));
        let written = (|| {
            let mut file = fs::File::create(&part)?;
            file.write_all(bytes)?;
            file.sync_all()
        })();
        if let Err(error) = written {
            drop(fs::remove_file(&part));
            return Err(io_error(&error));
        }
        if fresh && path.exists() {
            drop(fs::remove_file(&part));
            return Err(StoreError::Exists);
        }
        fs::rename(&part, path).map_err(|error| {
            drop(fs::remove_file(&part));
            io_error(&error)
        })
    }
}

impl Store for Disk {
    fn root(&self) -> String {
        String::new()
    }

    fn list(&self, folder: &str) -> StoreResult<Vec<Object>> {
        let mut objects = Vec::new();
        let entries = fs::read_dir(self.path(folder)?).map_err(|error| io_error(&error))?;
        for entry in entries {
            let entry = entry.map_err(|error| io_error(&error))?;
            // A name that is no text is none a backup wrote.
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with(PART) {
                continue;
            }
            let metadata = entry.metadata().map_err(|error| io_error(&error))?;
            objects.push(Self::object(&join(folder, &name)?, &metadata));
        }
        Ok(objects)
    }

    fn make_folder(&self, parent: &str, name: &str) -> StoreResult<Object> {
        let id = join(parent, name)?;
        let path = self.path(&id)?;
        fs::create_dir(&path).map_err(|error| io_error(&error))?;
        let metadata = fs::metadata(&path).map_err(|error| io_error(&error))?;
        Ok(Self::object(&id, &metadata))
    }

    fn create(&self, parent: &str, name: &str, bytes: &[u8]) -> StoreResult<()> {
        let path = self.path(&join(parent, name)?)?;
        if path.exists() {
            return Err(StoreError::Exists);
        }
        Self::write(&path, bytes, true)
    }

    fn replace(&self, object: &Object, bytes: &[u8]) -> StoreResult<()> {
        let path = self.path(&object.id)?;
        let now = fs::metadata(&path).map_err(|error| io_error(&error))?;
        if revision(&now) != object.revision {
            return Err(StoreError::Changed);
        }
        Self::write(&path, bytes, false)
    }

    fn read(&self, object: &Object, most: u64) -> StoreResult<Vec<u8>> {
        self.read_at(&object.id, 0, most).map(|(bytes, _)| bytes)
    }

    fn remove(&self, object: &Object) -> StoreResult<()> {
        if object.id.is_empty() {
            return Err(StoreError::Refused("the folder itself stays".to_owned()));
        }
        let path = self.path(&object.id)?;
        let metadata = fs::metadata(&path).map_err(|error| io_error(&error))?;
        let removed = if metadata.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        removed.map_err(|error| io_error(&error))
    }
}

/// A disk another process opens, asked one step at a time: what a device's daemon keeps a backup
/// on a person's disk through, when it runs as an account that does not read it. The steps are
/// plain values ([`Ask`], [`Answer`]), carried by whatever links the two; [`Steps`] carries them
/// out on the disk, and [`Asked`] is the store on the side that asks.
pub mod remote {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Serialize};

    use super::Disk;
    use crate::place::MAX_OBJECT;
    use crate::store::{Object, Store, StoreError, StoreResult};

    /// The provider the person's session answers the steps under, on the device's dispatch.
    pub const PROVIDER: &str = "session.backup-disks";
    /// The resource and action a step is asked as.
    pub const RESOURCE: &str = "backup-disks";
    pub const ACTION: &str = "step";

    /// The most bytes one step carries: a link carries a step as one frame, and base64 makes
    /// them a third larger.
    pub const PIECE: u64 = 384 * 1024;

    /// Which disk: a drive by its file system's id, wherever it is mounted, or a folder by its
    /// path on the computer that answers.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case", tag = "kind")]
    pub enum Which {
        Drive { uuid: String },
        Folder { path: String },
    }

    /// Where an object sent in pieces goes once whole.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case", tag = "as")]
    pub enum Put {
        New { parent: String, name: String },
        Instead { object: Object },
    }

    /// One step on the disk.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case", tag = "step")]
    pub enum Ask {
        List {
            folder: String,
        },
        MakeFolder {
            parent: String,
            name: String,
        },
        /// At most [`PIECE`] bytes of the object `id`, from `at` on.
        Read {
            id: String,
            at: u64,
        },
        /// A piece of the object the asker calls `upload`, in order.
        Send {
            upload: u64,
            bytes: String,
        },
        /// The object `upload`, whole: kept as `put` says.
        Keep {
            upload: u64,
            put: Put,
        },
        /// The object `upload` is not sent after all.
        Drop {
            upload: u64,
        },
        Remove {
            object: Object,
        },
    }

    /// What a step came to.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case", tag = "answer")]
    pub enum Answer {
        Object { object: Object },
        Objects { objects: Vec<Object> },
        Piece { bytes: String, total: u64 },
        Done,
        Failed { why: Why, said: String },
    }

    /// Why a step failed, as the side that asks tells it on.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Why {
        NotFound,
        Exists,
        Changed,
        Other,
        Unplugged,
    }

    /// What a step comes to when `error` stopped it.
    #[must_use]
    pub fn failed(error: &StoreError) -> Answer {
        let why = match error {
            StoreError::NotFound => Why::NotFound,
            StoreError::Exists => Why::Exists,
            StoreError::Changed => Why::Changed,
            StoreError::Unplugged => Why::Unplugged,
            StoreError::Refused(_) | StoreError::Unanswered(_) => Why::Other,
        };
        Answer::Failed {
            why,
            said: error.to_string(),
        }
    }

    /// The side that carries steps out: the objects on their way, between their pieces.
    #[derive(Default)]
    pub struct Steps {
        sending: Mutex<HashMap<u64, Vec<u8>>>,
    }

    impl Steps {
        #[must_use]
        pub fn new() -> Self {
            Self::default()
        }

        /// Carry `ask` out on `disk`.
        pub fn answer(&self, disk: &Disk, ask: Ask) -> Answer {
            match self.step(disk, ask) {
                Ok(answer) => answer,
                Err(error) => failed(&error),
            }
        }

        fn sending(&self) -> MutexGuard<'_, HashMap<u64, Vec<u8>>> {
            self.sending.lock().unwrap_or_else(PoisonError::into_inner)
        }

        /// `bytes` after what the object `upload` was sent so far.
        fn append(&self, upload: u64, bytes: &[u8]) -> StoreResult<()> {
            let mut sending = self.sending();
            let object = sending.entry(upload).or_default();
            let fits = (object.len() as u64).saturating_add(bytes.len() as u64) <= MAX_OBJECT;
            if fits {
                object.extend_from_slice(bytes);
            } else {
                sending.remove(&upload);
            }
            drop(sending);
            if fits {
                Ok(())
            } else {
                Err(StoreError::Refused("the object is too large".to_owned()))
            }
        }

        fn step(&self, disk: &Disk, ask: Ask) -> StoreResult<Answer> {
            Ok(match ask {
                Ask::List { folder } => Answer::Objects {
                    objects: disk.list(&folder)?,
                },
                Ask::MakeFolder { parent, name } => Answer::Object {
                    object: disk.make_folder(&parent, &name)?,
                },
                Ask::Read { id, at } => {
                    let (bytes, total) = disk.read_at(&id, at, PIECE)?;
                    Answer::Piece {
                        bytes: STANDARD.encode(bytes),
                        total,
                    }
                }
                Ask::Send { upload, bytes } => {
                    self.append(upload, &decode(&bytes)?)?;
                    Answer::Done
                }
                Ask::Keep { upload, put } => {
                    let bytes = self.sending().remove(&upload).unwrap_or_default();
                    match put {
                        Put::New { parent, name } => disk.create(&parent, &name, &bytes)?,
                        Put::Instead { object } => disk.replace(&object, &bytes)?,
                    }
                    Answer::Done
                }
                Ask::Drop { upload } => {
                    self.sending().remove(&upload);
                    Answer::Done
                }
                Ask::Remove { object } => {
                    disk.remove(&object)?;
                    Answer::Done
                }
            })
        }
    }

    fn decode(bytes: &str) -> StoreResult<Vec<u8>> {
        STANDARD
            .decode(bytes)
            .map_err(|_| StoreError::Refused("the bytes are not base64".to_owned()))
    }

    /// Asks one step of the disk, answered with what it came to or why it was not asked.
    pub type Asking = dyn Fn(Ask) -> Result<Answer, StoreError> + Send + Sync;

    /// The disk another process opens, as a store: each step asked of it through `asking`.
    #[derive(Clone)]
    pub struct Asked {
        asking: Arc<Asking>,
    }

    /// Tells this process's uploads apart, with its id and the moment it began.
    static UPLOADS: AtomicU64 = AtomicU64::new(0);

    fn upload_id() -> u64 {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&std::process::id().to_le_bytes());
        hasher.update(&UPLOADS.fetch_add(1, Ordering::Relaxed).to_le_bytes());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |at| at.as_nanos());
        hasher.update(&now.to_le_bytes());
        let mut id = [0; 8];
        id.copy_from_slice(&hasher.finalize().as_bytes()[..8]);
        u64::from_le_bytes(id)
    }

    impl Asked {
        pub fn new(asking: Arc<Asking>) -> Self {
            Self { asking }
        }

        fn ask(&self, ask: Ask) -> StoreResult<Answer> {
            match (self.asking)(ask) {
                Ok(Answer::Failed { why, said }) => Err(match why {
                    Why::NotFound => StoreError::NotFound,
                    Why::Exists => StoreError::Exists,
                    Why::Changed => StoreError::Changed,
                    Why::Unplugged => StoreError::Unplugged,
                    Why::Other => StoreError::Refused(said),
                }),
                result => result,
            }
        }

        fn done(&self, ask: Ask) -> StoreResult<()> {
            match self.ask(ask)? {
                Answer::Done => Ok(()),
                other => Err(unexpected(&other)),
            }
        }

        /// Send `bytes` a piece at a time, then keep them as `put` says.
        fn put(&self, put: Put, bytes: &[u8]) -> StoreResult<()> {
            let upload = upload_id();
            let sent = bytes
                .chunks(usize::try_from(PIECE).unwrap_or(usize::MAX))
                .try_for_each(|piece| {
                    self.done(Ask::Send {
                        upload,
                        bytes: STANDARD.encode(piece),
                    })
                })
                .and_then(|()| self.done(Ask::Keep { upload, put }));
            if sent.is_err() {
                drop(self.done(Ask::Drop { upload }));
            }
            sent
        }
    }

    fn unexpected(answer: &Answer) -> StoreError {
        StoreError::Refused(format!("the disk answered another step: {answer:?}"))
    }

    impl Store for Asked {
        fn root(&self) -> String {
            String::new()
        }

        fn list(&self, folder: &str) -> StoreResult<Vec<Object>> {
            match self.ask(Ask::List {
                folder: folder.to_owned(),
            })? {
                Answer::Objects { objects } => Ok(objects),
                other => Err(unexpected(&other)),
            }
        }

        fn make_folder(&self, parent: &str, name: &str) -> StoreResult<Object> {
            match self.ask(Ask::MakeFolder {
                parent: parent.to_owned(),
                name: name.to_owned(),
            })? {
                Answer::Object { object } => Ok(object),
                other => Err(unexpected(&other)),
            }
        }

        fn create(&self, parent: &str, name: &str, bytes: &[u8]) -> StoreResult<()> {
            let put = Put::New {
                parent: parent.to_owned(),
                name: name.to_owned(),
            };
            self.put(put, bytes)
        }

        fn replace(&self, object: &Object, bytes: &[u8]) -> StoreResult<()> {
            let put = Put::Instead {
                object: object.clone(),
            };
            self.put(put, bytes)
        }

        fn read(&self, object: &Object, most: u64) -> StoreResult<Vec<u8>> {
            let mut bytes = Vec::new();
            loop {
                let at = bytes.len() as u64;
                let Answer::Piece {
                    bytes: piece,
                    total,
                } = self.ask(Ask::Read {
                    id: object.id.clone(),
                    at,
                })?
                else {
                    return Err(StoreError::Refused("the disk answered no bytes".to_owned()));
                };
                let piece = decode(&piece)?;
                let empty = piece.is_empty();
                bytes.extend(piece);
                if empty || bytes.len() as u64 >= total.min(most) {
                    bytes.truncate(usize::try_from(most).unwrap_or(usize::MAX));
                    return Ok(bytes);
                }
            }
        }

        fn remove(&self, object: &Object) -> StoreResult<()> {
            self.done(Ask::Remove {
                object: object.clone(),
            })
        }
    }
}
