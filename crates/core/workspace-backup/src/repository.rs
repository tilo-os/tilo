//! One backup in one folder of a place: its description, its runs and its chunks.
//!
//! ```text
//! <folder>/backup.json        the description: format, id, key check, the owners' key slots
//! <folder>/runs/<name>        one sealed, signed run summary each
//! <folder>/chunks/<ab>/<name> one sealed chunk each, under the first two letters of its name
//! ```
//!
//! Every name under `runs` and `chunks` is a keyed hash ([`BackupKey`]): the place learns how
//! many runs and chunks there are, and their sizes, and nothing of what they hold.
//!
//! One device works on a backup at a time: whoever runs it holds the plan's claim, so a prune
//! never collects the chunks of a run still being written.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::{Arc, Mutex};

use cloud_source::{CloudSource, Item, ItemId};
use fs_content::{ChunkRef, Streamed};
use serde::{Deserialize, Serialize};
use tilo_seal::{Context, Label, PublicKey, SecretKey, envelope};
use zeroize::Zeroizing;

use crate::key::{BackupKey, KeySlot};
use crate::place::Folder;
use crate::retention::{Retention, retained};
use crate::run::{Entry, Run, RunBody, RunSummary, Signed, Snapshot, Totals, What, signed_bytes};
use crate::{Error, FORMAT, Problem, ProblemKind, Progress, Result, Signer, Stop};

/// The object that describes a backup.
const DESCRIPTION: &str = "backup.json";
/// What the key check seals: a key that opens it is this backup's.
const CHECK: &[u8] = b"tilo workspace backup";
/// How much of an item is read at a time.
const READ_BLOCK: usize = 1024 * 1024;

/// A backup's description, as its folder keeps it in the clear: nothing in it opens the backup
/// without an owner's secret-sync key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Description {
    pub format: u32,
    /// The backup's id, random, which its key slots and key check are bound to.
    pub id: String,
    /// [`CHECK`] sealed under the key (hex).
    pub check: String,
    /// The key, sealed to each owner.
    pub slots: Vec<KeySlot>,
}

/// One backup, opened with its key.
pub struct Repository {
    root: Folder,
    key: BackupKey,
    description: Mutex<Description>,
    runs: Folder,
    chunks: Folder,
    /// The chunk folders looked at so far, by the two letters they are named by: each one's
    /// folder once it exists, and the chunks it holds.
    held: Mutex<BTreeMap<String, Held>>,
}

#[derive(Clone, Default)]
struct Held {
    folder: Option<Folder>,
    chunks: BTreeMap<String, Item>,
}

/// What a verification found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verified {
    pub chunks: u64,
    pub bytes: u64,
    pub problems: Vec<Problem>,
}

/// What a prune removed, and what the backup holds after it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// The runs removed, by their ids.
    pub runs: Vec<String>,
    pub chunks: u64,
    pub freed_bytes: u64,
    /// What the place holds of the backup now.
    pub stored_bytes: u64,
}

/// The runs a backup holds, and the ones that do not read as written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub runs: Vec<Run>,
    pub problems: Vec<Problem>,
}

impl Repository {
    /// The description of the backup in `folder`, if it holds one.
    pub fn describe(source: &Arc<dyn CloudSource>, folder: &ItemId) -> Result<Option<Description>> {
        let root = Folder::new(Arc::clone(source), folder.clone());
        let Some(item) = root.list()?.remove(DESCRIPTION) else {
            return Ok(None);
        };
        let bytes = root.read(&item)?;
        let description: Description = serde_json::from_slice(&bytes)
            .map_err(|error| Error::Format(format!("its description: {error}")))?;
        if description.format != FORMAT {
            return Err(Error::Format(format!(
                "it is of format {}, and this device reads {FORMAT}",
                description.format
            )));
        }
        Ok(Some(description))
    }

    /// The backup in `folder`, made there under `key` with a slot for each of `owners` (each
    /// their root key in hex and their secret-sync key) when the folder holds none yet; when it
    /// holds one, opened with `key`, with a slot added for each of `owners` it has none for.
    pub fn create(
        source: &Arc<dyn CloudSource>,
        folder: &ItemId,
        key: BackupKey,
        owners: &[(String, PublicKey)],
    ) -> Result<Self> {
        if Self::describe(source, folder)?.is_some() {
            let repository = Self::open(source, folder, key)?;
            for (person, public) in owners {
                repository.add_owner(person, public)?;
            }
            return Ok(repository);
        }
        let mut id = [0_u8; 16];
        tilo_seal::fill_random(&mut id).map_err(|error| Error::Format(error.to_string()))?;
        let id = hex::encode(id);
        let check = envelope::seal(key.sealing(), check_context(&id), CHECK)
            .map_err(|error| Error::Format(error.to_string()))?;
        let slots = owners
            .iter()
            .map(|(person, public)| key.seal_to(&id, person, public))
            .collect::<Result<Vec<_>>>()?;
        let description = Description {
            format: FORMAT,
            id,
            check: hex::encode(check),
            slots,
        };
        let root = Folder::new(Arc::clone(source), folder.clone());
        root.put(DESCRIPTION, json(&description)?)?;
        Self::opened(root, key, description)
    }

    /// The backup in `folder`, opened with `key`.
    ///
    /// # Errors
    /// [`Error::NoRepository`] when the folder holds none, [`Error::WrongKey`] when the key is
    /// not its own.
    pub fn open(source: &Arc<dyn CloudSource>, folder: &ItemId, key: BackupKey) -> Result<Self> {
        let description = Self::describe(source, folder)?.ok_or(Error::NoRepository)?;
        let check = hex::decode(&description.check).map_err(|_| Error::WrongKey)?;
        let opened = envelope::open(key.sealing(), check_context(&description.id), &check)
            .map_err(|_| Error::WrongKey)?;
        if opened.as_slice() != CHECK {
            return Err(Error::WrongKey);
        }
        Self::opened(
            Folder::new(Arc::clone(source), folder.clone()),
            key,
            description,
        )
    }

    /// The backup in `folder`, opened by the owner `person` with their secret-sync key: what a
    /// device that holds none of the workspaces it keeps (a new one, after a loss) opens it with.
    pub fn unlock(
        source: &Arc<dyn CloudSource>,
        folder: &ItemId,
        person: &str,
        secret: &SecretKey,
    ) -> Result<Self> {
        let description = Self::describe(source, folder)?.ok_or(Error::NoRepository)?;
        let slot = description
            .slots
            .iter()
            .find(|slot| slot.person == person)
            .ok_or(Error::WrongKey)?;
        let key = BackupKey::open_slot(&description.id, slot, secret)?;
        Self::open(source, folder, key)
    }

    fn opened(root: Folder, key: BackupKey, description: Description) -> Result<Self> {
        let runs = root.child("runs")?;
        let chunks = root.child("chunks")?;
        Ok(Self {
            root,
            key,
            description: Mutex::new(description),
            runs,
            chunks,
            held: Mutex::new(BTreeMap::new()),
        })
    }

    /// The backup's description as it stands.
    pub fn description(&self) -> Description {
        self.description
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Seal the key to exactly `owners`: a new owner gets a slot, one who is no owner any more
    /// loses theirs.
    pub fn set_owners(&self, owners: &[(String, PublicKey)]) -> Result<()> {
        let mut description = self.description();
        let mut slots = Vec::new();
        for (person, public) in owners {
            match description.slots.iter().find(|slot| &slot.person == person) {
                Some(slot) => slots.push(slot.clone()),
                None => slots.push(self.key.seal_to(&description.id, person, public)?),
            }
        }
        if slots == description.slots {
            return Ok(());
        }
        description.slots = slots;
        self.root.put(DESCRIPTION, json(&description)?)?;
        *self
            .description
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = description;
        Ok(())
    }

    /// Seal the key to `person` (their root key in hex) beside the owners it is sealed to
    /// already, when it is not sealed to them yet.
    pub fn add_owner(&self, person: &str, public: &PublicKey) -> Result<()> {
        let mut description = self.description();
        if description.slots.iter().any(|slot| slot.person == person) {
            return Ok(());
        }
        description
            .slots
            .push(self.key.seal_to(&description.id, person, public)?);
        self.root.put(DESCRIPTION, json(&description)?)?;
        *self
            .description
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = description;
        Ok(())
    }

    /// Keep `snapshot` as a new run, signed by `signer`, sending only the chunks the place does
    /// not hold yet. The run exists once its summary is written, last: stopped or failed before
    /// that, no run is left, and the chunks it sent are collected by the next prune.
    pub fn back_up(
        &self,
        snapshot: Snapshot,
        signer: &dyn Signer,
        stop: &Stop,
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<Run> {
        let Snapshot {
            plan,
            workspace,
            workspace_name,
            label,
            keep,
            by_hand,
            at_ms,
            items,
            files,
        } = snapshot;
        let mut sending = Sending {
            stop,
            progress: Progress {
                items: items.len() as u64,
                bytes: items.iter().map(|item| item.size).sum(),
                ..Progress::default()
            },
            totals: Totals {
                files: files.iter().filter(|file| !file.folder).count() as u64,
                ..Totals::default()
            },
            report: progress,
        };
        let mut entries = Vec::with_capacity(items.len());
        for item in items {
            stop.check()?;
            let what = item.what;
            let reader = (item.open)().map_err(|error| Error::Read {
                what: what.to_string(),
                error,
            })?;
            let chunks = self.store(reader, item.size, &what.to_string(), &mut sending)?;
            if matches!(what, What::Document { .. }) {
                sending.totals.documents = sending.totals.documents.saturating_add(1);
            }
            sending.totals.bytes = sending.totals.bytes.saturating_add(item.size);
            sending.progress.items_done = sending.progress.items_done.saturating_add(1);
            (sending.report)(&sending.progress);
            entries.push(Entry {
                what,
                size: item.size,
                chunks,
            });
        }
        let body = json(&RunBody { entries, files })?;
        let body_len = body.len() as u64;
        let body = self.store(
            std::io::Cursor::new(body),
            body_len,
            "the run's listing",
            &mut sending,
        )?;
        // The last moment a stop is heard: once the summary is written, the run is whole.
        stop.check()?;
        let mut nonce = [0_u8; 8];
        tilo_seal::fill_random(&mut nonce).map_err(|error| Error::Format(error.to_string()))?;
        let run = format!("{at_ms}-{}", hex::encode(nonce));
        let device = hex::encode(signer.device());
        let summary = RunSummary {
            format: FORMAT,
            run: run.clone(),
            plan,
            workspace,
            workspace_name,
            label,
            keep,
            by_hand,
            at_ms,
            finished_ms: tilo_now_ms(),
            device: device.clone(),
            totals: sending.totals,
            body,
        };
        let text =
            serde_json::to_string(&summary).map_err(|error| Error::Format(error.to_string()))?;
        let signature = hex::encode(signer.sign(&signed_bytes(&text)));
        let written = json(&Signed {
            summary: text,
            device,
            signature,
        })?;
        let name = self.key.run_name(&run);
        let sealed = self.seal(&run_context(&name), &written)?;
        self.runs.put_new(&name, sealed)?;
        Ok(Run { name, summary })
    }

    /// Every run the backup holds, newest first, each opened under the key and its signature
    /// checked; a run that does not open, or whose signature or name does not match what it
    /// holds, is named among the problems and not listed.
    pub fn runs(&self) -> Result<Listing> {
        let mut listing = Listing::default();
        for (name, item) in self.runs.list()? {
            let altered = |listing: &mut Listing| {
                listing.problems.push(Problem {
                    object: format!("runs/{name}"),
                    holds: "a run's manifest".to_owned(),
                    kind: ProblemKind::Altered,
                });
            };
            let bytes = self.runs.read(&item)?;
            match self.open_run(&name, &bytes) {
                Some(summary) => listing.runs.push(Run {
                    name: name.clone(),
                    summary,
                }),
                None => altered(&mut listing),
            }
        }
        listing
            .runs
            .sort_by_key(|run| std::cmp::Reverse(run.summary.at_ms));
        Ok(listing)
    }

    fn open_run(&self, name: &str, sealed: &[u8]) -> Option<RunSummary> {
        let opened = self.unseal(&run_context(name), sealed)?;
        let signed: Signed = serde_json::from_slice(&opened).ok()?;
        let mut device = [0_u8; 32];
        hex::decode_to_slice(&signed.device, &mut device).ok()?;
        let mut signature = [0_u8; 64];
        hex::decode_to_slice(&signed.signature, &mut signature).ok()?;
        ed25519_dalek::VerifyingKey::from_bytes(&device)
            .ok()?
            .verify_strict(
                &signed_bytes(&signed.summary),
                &ed25519_dalek::Signature::from_bytes(&signature),
            )
            .ok()?;
        let summary: RunSummary = serde_json::from_str(&signed.summary).ok()?;
        (summary.device == signed.device && self.key.run_name(&summary.run) == name)
            .then_some(summary)
    }

    /// Everything `run` keeps, item by item.
    pub fn body(&self, run: &Run) -> Result<RunBody> {
        let mut bytes = Vec::new();
        self.read_chunks(&run.summary.body, "the run's listing", &mut |part| {
            bytes.extend_from_slice(part);
            Ok(())
        })?;
        serde_json::from_slice(&bytes)
            .map_err(|error| Error::Format(format!("the run's listing: {error}")))
    }

    /// The bytes of `entry`, each chunk checked as it is read.
    pub fn read_entry(&self, entry: &Entry) -> Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity(usize::try_from(entry.size).unwrap_or(0));
        self.read_entry_with(entry, &mut |part| {
            bytes.extend_from_slice(part);
            Ok(())
        })?;
        Ok(bytes)
    }

    /// Hand the bytes of `entry` to `out` a chunk at a time, each checked before it is handed.
    pub fn read_entry_with(
        &self,
        entry: &Entry,
        out: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        self.read_chunks(&entry.chunks, &entry.what.to_string(), out)
    }

    /// Read every chunk `run` names back from the place and check it: that it is there, opens
    /// under the key, and holds the content its name and the run say.
    pub fn verify(
        &self,
        run: &Run,
        stop: &Stop,
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<Verified> {
        let mut verified = Verified::default();
        let body = match self.body(run) {
            Ok(body) => body,
            Err(Error::Damaged(problems)) => {
                verified.problems = problems;
                return Ok(verified);
            }
            Err(error) => return Err(error),
        };
        let mut seen = BTreeSet::new();
        let mut state = Progress {
            items: body.entries.len() as u64,
            bytes: body.entries.iter().map(|entry| entry.size).sum(),
            ..Progress::default()
        };
        for entry in &body.entries {
            for chunk in &entry.chunks {
                stop.check()?;
                state.bytes_done = state.bytes_done.saturating_add(u64::from(chunk.len));
                if !seen.insert(chunk.hash) {
                    continue;
                }
                match self.read_chunk(chunk, &entry.what.to_string()) {
                    Ok(_) => {
                        verified.chunks = verified.chunks.saturating_add(1);
                        verified.bytes = verified.bytes.saturating_add(u64::from(chunk.len));
                    }
                    Err(Error::Damaged(problems)) => verified.problems.extend(problems),
                    Err(error) => return Err(error),
                }
            }
            state.items_done = state.items_done.saturating_add(1);
            progress(&state);
        }
        Ok(verified)
    }

    /// Remove the runs `policy` no longer keeps of each workspace, then every chunk no kept run
    /// names: a run leaves the listing before any chunk of it goes, so a prune cut short never
    /// leaves a run with chunks missing.
    ///
    /// # Errors
    /// [`Error::Damaged`] when a kept run's listing does not read: what it names is not known,
    /// so no chunk is collected.
    pub fn prune(&self, policy: &Retention, stop: &Stop) -> Result<Pruned> {
        let listing = self.runs()?;
        let mut by_workspace: BTreeMap<&str, Vec<(String, u64, bool)>> = BTreeMap::new();
        for run in &listing.runs {
            by_workspace
                .entry(run.summary.workspace.as_str())
                .or_default()
                .push((
                    run.name.clone(),
                    u64::try_from(run.summary.at_ms / 1000).unwrap_or(0),
                    run.summary.keep,
                ));
        }
        let kept: BTreeSet<String> = by_workspace
            .values()
            .flat_map(|runs| retained(runs, policy))
            .collect();
        let mut pruned = Pruned::default();
        let listed = self.runs.list()?;
        for run in &listing.runs {
            if kept.contains(&run.name) {
                continue;
            }
            stop.check()?;
            if let Some(item) = listed.get(&run.name) {
                self.runs.remove(item)?;
            }
            pruned.runs.push(run.summary.run.clone());
        }
        let mut named = BTreeSet::new();
        for run in listing.runs.iter().filter(|run| kept.contains(&run.name)) {
            named.extend(run.summary.body.iter().map(|chunk| chunk.hash));
            let body = self.body(run)?;
            for entry in &body.entries {
                named.extend(entry.chunks.iter().map(|chunk| chunk.hash));
            }
        }
        let named: BTreeSet<String> = named.iter().map(|hash| self.key.chunk_name(hash)).collect();
        for (prefix, folder) in self.chunks.list()? {
            if !folder.is_folder() {
                continue;
            }
            let folder = Folder::new(self.source(), folder.id);
            for (name, item) in folder.list()? {
                let size = item.size.unwrap_or(0);
                if named.contains(&name) {
                    pruned.stored_bytes = pruned.stored_bytes.saturating_add(size);
                    continue;
                }
                stop.check()?;
                folder.remove(&item)?;
                pruned.chunks = pruned.chunks.saturating_add(1);
                pruned.freed_bytes = pruned.freed_bytes.saturating_add(size);
            }
            self.forget_held(&prefix);
        }
        Ok(pruned)
    }

    fn source(&self) -> Arc<dyn CloudSource> {
        self.root.source()
    }

    /// Cut what `reader` gives (`len` bytes) into chunks, send each the place does not hold
    /// yet, and answer the chunks in order.
    fn store(
        &self,
        mut reader: impl Read,
        len: u64,
        what: &str,
        sending: &mut Sending<'_>,
    ) -> Result<Vec<ChunkRef>> {
        let mut stream = Streamed::new(len, None);
        let mut failed: Option<Error> = None;
        let mut buf = vec![0_u8; READ_BLOCK];
        let unreadable = |error: std::io::Error| Error::Read {
            what: what.to_owned(),
            error,
        };
        loop {
            let n = match reader.read(&mut buf) {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                result => result.map_err(unreadable)?,
            };
            if n == 0 {
                break;
            }
            stream
                .push(buf.get(..n).unwrap_or_default(), &mut |chunk, bytes| {
                    if failed.is_none()
                        && let Err(error) = self.store_chunk(chunk, bytes, sending)
                    {
                        failed = Some(error);
                    }
                })
                .map_err(unreadable)?;
            if let Some(error) = failed.take() {
                return Err(error);
            }
        }
        let (manifest, _) = stream
            .finish(&mut |chunk, bytes| {
                if failed.is_none()
                    && let Err(error) = self.store_chunk(chunk, bytes, sending)
                {
                    failed = Some(error);
                }
            })
            .map_err(unreadable)?;
        if let Some(error) = failed {
            return Err(error);
        }
        Ok(manifest.chunks().to_vec())
    }

    fn store_chunk(&self, chunk: &ChunkRef, bytes: &[u8], sending: &mut Sending<'_>) -> Result<()> {
        sending.stop.check()?;
        let bytes = bytes.get(..chunk.len as usize).unwrap_or(bytes);
        let name = self.key.chunk_name(&chunk.hash);
        sending.totals.chunks = sending.totals.chunks.saturating_add(1);
        let len = bytes.len() as u64;
        sending.progress.bytes_done = sending.progress.bytes_done.saturating_add(len);
        let prefix = prefix_of(&name);
        let (present, folder) = self.with_held(&prefix, |held| {
            (held.chunks.contains_key(&name), held.folder.clone())
        })?;
        if !present {
            let folder = match folder {
                Some(folder) => folder,
                None => self.chunks.child(&prefix)?,
            };
            let sealed = self.seal(&chunk_context(&name), bytes)?;
            folder.put_new(&name, sealed)?;
            self.with_held(&prefix, |held| {
                held.folder = Some(folder);
                // Known held from now on; its item is looked up when it is read.
                held.chunks.insert(name.clone(), sent(&name));
            })?;
            sending.totals.sent_chunks = sending.totals.sent_chunks.saturating_add(1);
            sending.totals.sent_bytes = sending.totals.sent_bytes.saturating_add(len);
            sending.progress.sent_bytes = sending.progress.sent_bytes.saturating_add(len);
        }
        (sending.report)(&sending.progress);
        Ok(())
    }

    /// `f` over what the chunk folder `prefix` holds, looked at once and kept.
    fn with_held<T>(&self, prefix: &str, f: impl FnOnce(&mut Held) -> T) -> Result<T> {
        let known = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(prefix);
        if !known {
            let held = match self.chunks.existing_child(prefix)? {
                Some(folder) => Held {
                    chunks: folder.list()?,
                    folder: Some(folder),
                },
                None => Held::default(),
            };
            self.held
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(prefix.to_owned())
                .or_insert(held);
        }
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let answer = f(held.entry(prefix.to_owned()).or_default());
        drop(held);
        Ok(answer)
    }

    /// Forget what was seen of the chunk folder `prefix`: the next look lists it again.
    fn forget_held(&self, prefix: &str) {
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(prefix);
    }

    fn read_chunks(
        &self,
        chunks: &[ChunkRef],
        holds: &str,
        out: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        for chunk in chunks {
            let plain = self.read_chunk(chunk, holds)?;
            out(&plain)?;
        }
        Ok(())
    }

    /// One chunk read back and checked: there, opening under the key bound to its name, and
    /// holding what its hash says.
    fn read_chunk(&self, chunk: &ChunkRef, holds: &str) -> Result<Vec<u8>> {
        let name = self.key.chunk_name(&chunk.hash);
        let problem = |kind| {
            Error::Damaged(vec![Problem {
                object: format!("chunks/{}/{name}", prefix_of(&name)),
                holds: holds.to_owned(),
                kind,
            }])
        };
        let prefix = prefix_of(&name);
        let look = |held: &mut Held| {
            (
                held.chunks
                    .get(&name)
                    .filter(|item| !item.id.as_str().is_empty())
                    .cloned(),
                held.folder.clone(),
            )
        };
        let (item, folder) = if let (Some(item), Some(folder)) = self.with_held(&prefix, look)? {
            (item, folder)
        } else {
            // Sent by this run, or not there when last looked: look at the folder again.
            self.forget_held(&prefix);
            match self.with_held(&prefix, look)? {
                (Some(item), Some(folder)) => (item, folder),
                _ => return Err(problem(ProblemKind::Missing)),
            }
        };
        let sealed = match folder.read(&item) {
            Ok(sealed) => sealed,
            Err(Error::Place {
                error: cloud_source::Error::NotFound,
                ..
            }) => return Err(problem(ProblemKind::Missing)),
            Err(error) => return Err(error),
        };
        let plain = self
            .unseal(&chunk_context(&name), &sealed)
            .ok_or_else(|| problem(ProblemKind::Altered))?;
        if plain.len() != chunk.len as usize || *blake3::hash(&plain).as_bytes() != chunk.hash {
            return Err(problem(ProblemKind::Altered));
        }
        Ok(plain.to_vec())
    }

    fn seal(&self, context: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
        envelope::seal(
            self.key.sealing(),
            Context::new(Label::WorkspaceBackup, context),
            plain,
        )
        .map_err(|error| Error::Format(error.to_string()))
    }

    fn unseal(&self, context: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        envelope::open(
            self.key.sealing(),
            Context::new(Label::WorkspaceBackup, context),
            sealed,
        )
        .ok()
    }
}

/// The work a run is doing: what it sent and how far it has got.
struct Sending<'a> {
    stop: &'a Stop,
    progress: Progress,
    totals: Totals,
    report: &'a mut dyn FnMut(&Progress),
}

/// A chunk this run sent, before its folder is listed again.
fn sent(name: &str) -> Item {
    Item {
        id: ItemId::default(),
        parents: Vec::new(),
        name: name.to_owned(),
        kind: cloud_source::ItemKind::File,
        size: None,
        modified: None,
        revision: None,
        hashes: Vec::new(),
        mime: None,
    }
}

fn prefix_of(name: &str) -> String {
    name.get(..2).unwrap_or("00").to_owned()
}

fn check_context(id: &str) -> Context<'_> {
    Context::new(Label::WorkspaceBackup, id.as_bytes())
}

fn chunk_context(name: &str) -> Vec<u8> {
    [b"chunk/".as_slice(), name.as_bytes()].concat()
}

fn run_context(name: &str) -> Vec<u8> {
    [b"run/".as_slice(), name.as_bytes()].concat()
}

fn json(value: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|error| Error::Format(error.to_string()))
}

fn tilo_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}
