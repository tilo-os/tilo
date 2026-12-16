//! A namespace kept on disk document by document, every change of it kept the moment it is made.
//!
//! Each document of the tree (its own document, chunk 0, and each chunk) is kept in a file of its
//! own, `<chunk>.automerge`, saved whole now and then ([`KeptDocuments::keep`]): saving walks the
//! document, so it is not done on every change of a tree of thousands of files, but once its
//! journal holds eight times as many bytes as its save. Between two saves
//! each change is added to the document's journal, `<chunk>.changes`, as the namespace makes it
//! ([`KeptDocuments::journal`], what a mount hands every change to before it answers the request
//! that made it). Opening reads each document's save and then its journal, so a process killed at
//! any instant starts again holding every change it had answered for.
//!
//! A save replaces the journal it covers: before the document is saved the journal is set aside
//! as `<chunk>.changes.kept`, and changes made meanwhile go to a new journal; once the save is on
//! disk the journal set aside goes. A process killed between the two reads the old save, the
//! journal set aside and the new one, and a change read twice is one change.
//!
//! A journal holds frames, each its length and what it holds: a frame the process was killed
//! while adding is cut off where it ends, and only that frame is lost, never one before it.
//!
//! A frame holds either changes or one file action. A close answers once its file actions are in
//! the journal, one small write; the change they become is made later, once for many closes (a
//! copy's window of files is one change), and its frame says the number of the last file action
//! it holds. Opening reads the changes, then writes again each file action numbered past what the
//! document's changes cover ([`crate::namespace::Namespace::replay`]): exactly those, as a trash
//! that moved a file twice would put it back in the wrong folder.

use std::collections::BTreeMap;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};

use fs_protocol::TreeChunk;
use tilo_lock::MutexRecover as _;

use crate::generations::Generations;
use crate::namespace::{Intent, Namespace};

/// A document saved whole.
const SAVED: &str = "automerge";
/// A document's changes since it was saved.
const JOURNAL: &str = "changes";
/// A document's journal set aside while the save that covers it is written.
const SET_ASIDE: &str = "changes.kept";
/// Where each document stood at the workspace when this device last merged it: the record's
/// heads. Beside the documents, so a restart asks each record only what changed since.
const RECORDS: &str = "records";

/// The bit of a frame's length that says the frame names what it holds in its first byte. A
/// frame without it is changes alone, as journals held them before they kept file actions.
const TYPED: u32 = 1 << 31;
/// A frame of changes: the number of the last file action they hold, then the changes.
const CHANGES_FRAME: u8 = 1;
/// A frame of one file action: its number, then the action as JSON.
const INTENT_FRAME: u8 = 2;

/// Documents of the tree as read from disk: each chunk's number and its document.
pub type Documents = Vec<(TreeChunk, Vec<u8>)>;

/// A namespace's documents kept under one directory.
#[derive(Debug)]
pub struct KeptDocuments {
    dir: PathBuf,
    heads: Mutex<Heads>,
    /// Held for a whole save: two saves that ran at once would each set a journal aside, and the
    /// older one landing last would drop the newer one's changes with the journal it removed.
    keep: Mutex<()>,
    /// Whether a frame was added since the last [`Self::sync`]: a sync with nothing new to sync
    /// touches no file, so a mount's window costs nothing while nothing is written.
    unsynced: AtomicBool,
    /// The frames appended, and how many of them a sync made durable ([`Self::sync`]).
    pub(crate) generations: Generations,
    /// The journals asked for and written, so changes made while one is written go out together
    /// in the next ([`Self::journal`]).
    group: Mutex<Group>,
    /// Told when a journal of the group ends.
    grouped: Condvar,
    /// The file actions the journals read hold that no change on disk does, and the number the
    /// next file action takes: written again as the namespace opens ([`Self::opened`]).
    replay: Mutex<Replay>,
}

/// What [`KeptDocuments::opened`] writes again.
#[derive(Debug, Default)]
struct Replay {
    intents: Vec<Intent>,
    next: u64,
}

/// What one journal holds: its changes, the number of the last file action they hold, and the
/// file actions it kept.
#[derive(Default)]
struct Read {
    changes: Vec<u8>,
    covers: u64,
    intents: Vec<Intent>,
}

/// How far the journals asked for got: each [`KeptDocuments::journal`] takes a turn after its
/// change, and returns once a journal that read the namespace after that turn is written.
#[derive(Debug, Default)]
struct Group {
    /// Turns taken.
    asked: u64,
    /// Every turn up to this one is written.
    written: u64,
    /// Whether a journal is being written now.
    writing: bool,
}

/// A document saved to memory, to be written: which, the heads it holds, and its bytes.
type Saved = (TreeChunk, Vec<automerge::ChangeHash>, Vec<u8>);

/// One document's changes as they go to its journal, with the heads they leave it at.
struct Frame {
    chunk: TreeChunk,
    heads: Vec<automerge::ChangeHash>,
    /// The document's revision the heads were read at ([`Namespace::document_revision`]).
    revision: Option<u64>,
    /// The number of the last file action the changes hold.
    covers: u64,
    changes: Vec<u8>,
}

/// Where each document stands on disk.
#[derive(Debug, Default)]
struct Heads {
    /// The heads each document's save and journal hold together.
    journaled: BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>,
    /// The revision each document stood at when its [`Self::journaled`] heads were read from it:
    /// a document still at it changed nothing since, and its heads are not read again. A tree
    /// of a hundred thousand files is a hundred documents, and a write changes one.
    revisions: BTreeMap<TreeChunk, u64>,
    /// The heads each document's save holds.
    saved: BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>,
    /// Each journal a change was added to, open for appending: a copy of a photo library
    /// journals the tree and its chunk with every file, and opening and closing them each
    /// time would cost more than the changes. Set aside when the save that covers one is
    /// written, so nothing is added to a journal already on its way out.
    journals: BTreeMap<TreeChunk, std::sync::Arc<std::fs::File>>,
}

impl KeptDocuments {
    /// The documents kept in `dir`, made when it does not exist yet, and each document as kept
    /// there: its save, then its changes since, as one document (empty for none). A namespace
    /// opened from them is handed to [`Self::opened`] before anything is journaled.
    ///
    /// # Errors
    /// The directory or a document in it cannot be read.
    pub fn open(dir: &Path) -> io::Result<(Self, Documents)> {
        std::fs::create_dir_all(dir)?;
        let kept = Self {
            dir: dir.to_path_buf(),
            heads: Mutex::default(),
            keep: Mutex::default(),
            unsynced: AtomicBool::new(true),
            generations: Generations::default(),
            group: Mutex::default(),
            grouped: Condvar::new(),
            replay: Mutex::default(),
        };
        let documents = kept.documents()?;
        Ok((kept, documents))
    }

    /// The documents kept here now, as [`Self::open`] answers them: for a tree that opens on what
    /// a mount already keeps here.
    ///
    /// # Errors
    /// A document cannot be read.
    pub fn documents(&self) -> io::Result<Documents> {
        let mut chunks = std::collections::BTreeSet::new();
        for entry in std::fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if let Some(chunk) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.split_once('.'))
                .filter(|(_, kind)| [SAVED, JOURNAL, SET_ASIDE].contains(kind))
                .and_then(|(number, _)| number.parse::<TreeChunk>().ok())
            {
                chunks.insert(chunk);
            }
        }
        let mut documents = Vec::new();
        let mut replay = Replay {
            intents: Vec::new(),
            next: 1,
        };
        for chunk in chunks {
            let mut bytes = read_or_none(&file(&self.dir, chunk, SAVED))?;
            let mut kept = Read::default();
            for kind in [SET_ASIDE, JOURNAL] {
                let read = frames(chunk, &read_or_none(&file(&self.dir, chunk, kind))?);
                bytes.extend(read.changes);
                kept.covers = kept.covers.max(read.covers);
                kept.intents.extend(read.intents);
            }
            replay.next = replay.next.max(kept.covers.saturating_add(1));
            for intent in kept.intents {
                replay.next = replay.next.max(intent.number.saturating_add(1));
                if intent.number > kept.covers {
                    replay.intents.push(intent);
                }
            }
            documents.push((chunk, bytes));
        }
        replay.intents.sort_by_key(|intent| intent.number);
        *self.replay.lock_recover() = replay;
        Ok(documents)
    }

    /// The documents [`Self::open`] answered, saves alone: what a namespace opens from when a
    /// journal does not read (damaged on disk), losing only the changes since each save.
    ///
    /// # Errors
    /// A save cannot be read.
    pub fn saved_only(&self) -> io::Result<Documents> {
        // The file actions build on the journals' changes, which are not read.
        self.replay.lock_recover().intents.clear();
        let mut documents = Vec::new();
        for entry in std::fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if let Some(chunk) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".automerge"))
                .and_then(|number| number.parse::<TreeChunk>().ok())
            {
                documents.push((chunk, std::fs::read(&path)?));
            }
        }
        Ok(documents)
    }

    /// Let go of everything kept here: the documents, their journals and where each record stood.
    /// A namespace opened next starts new.
    ///
    /// # Errors
    /// A file cannot be removed.
    pub fn forget(&self) -> io::Result<()> {
        let _keeping = self.keep.lock_recover();
        *self.heads.lock_recover() = Heads::default();
        *self.replay.lock_recover() = Replay::default();
        for entry in std::fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if path.is_file() {
                std::fs::remove_file(&path)?;
            }
        }
        Ok(())
    }

    /// Where each document of the tree stood at the workspace when this device last merged it:
    /// its record's heads, as [`Self::keep_records`] wrote them. A restarted process asks each
    /// record only what changed since those heads, instead of reading what the workspace holds
    /// of it whole again.
    ///
    /// # Errors
    /// The file cannot be read, or a line in it is not what [`Self::keep_records`] writes.
    pub fn records(&self) -> io::Result<BTreeMap<TreeChunk, Vec<[u8; 32]>>> {
        let mut records = BTreeMap::new();
        let Ok(text) = std::fs::read_to_string(self.dir.join(RECORDS)) else {
            return Ok(records);
        };
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let mut words = line.split_whitespace();
            let chunk = words
                .next()
                .and_then(|chunk| chunk.parse::<TreeChunk>().ok())
                .ok_or_else(|| io::Error::other(format!("not a record line: {line}")))?;
            let mut heads = Vec::new();
            for word in words {
                let head = hex::decode(word)
                    .ok()
                    .and_then(|head| <[u8; 32]>::try_from(head).ok())
                    .ok_or_else(|| io::Error::other(format!("not a head: {word}")))?;
                heads.push(head);
            }
            records.insert(chunk, heads);
        }
        Ok(records)
    }

    /// Keep where each document stood at the workspace, as [`Self::records`] reads it back.
    ///
    /// Written after the documents are on disk, so a record's heads never say this device merged
    /// a change its own disk lost.
    ///
    /// # Errors
    /// The file cannot be written, or a sync of the journals failed.
    pub fn keep_records(&self, records: &BTreeMap<TreeChunk, Vec<[u8; 32]>>) -> io::Result<()> {
        // A journal that failed to sync keeps no merge: records standing past it would never
        // ask for those changes again.
        self.generations.check()?;
        let mut text = String::new();
        for (chunk, heads) in records {
            text.push_str(&chunk.to_string());
            for head in heads {
                text.push(' ');
                text.push_str(&hex::encode(head));
            }
            text.push('\n');
        }
        tilo_files::native::atomic::write_with_mode(&self.dir.join(RECORDS), text.as_bytes(), 0o600)
    }

    /// `namespace` was opened from what [`Self::open`] answered, which held each document at
    /// `read` ([`Namespace::from_documents_read`]; none for a namespace made new): the file
    /// actions the journals kept that no change on disk holds are written again, and what opening
    /// changed since is journaled now. A document kept here that `read` does not name was made
    /// anew in place of what was kept of it (founded again): it is saved whole now, and its
    /// journal goes, whose changes build on the document it replaced. From now on the namespace
    /// keeps each file action for the journal ([`Namespace::keep_intents`]).
    ///
    /// # Errors
    /// A journal could not be added to, or a document made anew could not be saved.
    pub fn opened(
        &self,
        namespace: &mut Namespace,
        mut read: BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>,
    ) -> io::Result<()> {
        let replay = std::mem::take(&mut *self.replay.lock_recover());
        namespace.replay(&replay.intents);
        namespace.keep_intents(replay.next);
        for (chunk, heads) in namespace.document_heads() {
            let kept = [SAVED, JOURNAL, SET_ASIDE]
                .iter()
                .any(|kind| file(&self.dir, chunk, kind).exists());
            if read.contains_key(&chunk) || !kept {
                continue;
            }
            let Some(bytes) = namespace.save_document(chunk) else {
                continue;
            };
            // The save lands before the journals go: a process killed between the two reads the
            // new document, and the journal's changes, which build on none of it, are not read
            // into it.
            tilo_files::native::atomic::write_with_mode(
                &file(&self.dir, chunk, SAVED),
                &bytes,
                0o600,
            )?;
            remove_or_none(&file(&self.dir, chunk, JOURNAL))?;
            remove_or_none(&file(&self.dir, chunk, SET_ASIDE))?;
            read.insert(chunk, heads);
        }
        {
            let mut kept = self.heads.lock_recover();
            kept.saved.clone_from(&read);
            kept.journaled = read;
            kept.revisions.clear();
        }
        self.journal_locked(namespace)
    }

    /// Keep on disk what `namespace` changed since it was last kept, before anything answers for
    /// it: the file actions written since, one small frame each, read under the namespace's lock
    /// (`held`, the caller's hold of it, or one taken here) and written once it is let go, so a
    /// write to the disk is the writer's wait, never a reader's. The change they become is made
    /// and journaled later, once for many ([`Self::keep`], [`Self::journal_locked`]).
    ///
    /// A document holding an edit no file action makes again has its changes journaled instead
    /// ([`Self::journal_changes`]).
    ///
    /// # Errors
    /// A journal could not be added to; what was journaled before it is kept.
    pub fn journal(
        &self,
        namespace: &Mutex<Namespace>,
        held: Option<std::sync::MutexGuard<'_, Namespace>>,
    ) -> io::Result<()> {
        let mut locked = held.unwrap_or_else(|| namespace.lock_recover());
        if locked.holds_unjournaled() {
            drop(locked);
            return self.journal_changes(namespace);
        }
        let intents = locked.take_intents(None);
        // Taken before the namespace is let go: a journal of changes, which takes the namespace
        // and then this, writes after these intents, never before them. Taken when there are none
        // too: a journal of changes that let go of the actions this step wrote, as its frames
        // hold them, writes those frames under this hold, and the step is answered once they
        // are written.
        let mut kept = self.heads.lock_recover();
        drop(locked);
        if intents.is_empty() {
            return Ok(());
        }
        self.append_intents(&mut kept, &intents)
    }

    /// Add what each document of `namespace` changed since it was last kept to its journal,
    /// after the file actions written since: every change made so far is committed. What changed
    /// is read under the namespace's lock; the frames are written once it is let go.
    ///
    /// The tree's own document goes last. It lists the chunks, and a process that ends between
    /// two documents' frames must not come back with a tree that lists a chunk whose nodes it
    /// never journaled: that tree would go out naming a chunk nobody holds. A chunk journaled
    /// before the tree that lists it is only a chunk not listed yet.
    ///
    /// # Errors
    /// A journal could not be added to; the documents journaled before it are kept.
    ///
    /// Journals are written in groups: a change made while another change's frames are being
    /// written waits for them, and the next journal then carries every change made meanwhile,
    /// one frame per document for all of them, so a burst of closes shares its writes.
    pub fn journal_changes(&self, namespace: &Mutex<Namespace>) -> io::Result<()> {
        let mut group = self.group.lock_recover();
        group.asked = group.asked.saturating_add(1);
        let turn = group.asked;
        while group.writing && group.written < turn {
            group = self
                .grouped
                .wait(group)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        if group.written >= turn {
            return Ok(());
        }
        // Every turn taken so far was taken after its change was made, so the namespace read
        // below holds all of them.
        group.writing = true;
        let covers = group.asked;
        drop(group);
        let written = self.journal_now(namespace);
        let mut group = self.group.lock_recover();
        group.writing = false;
        if written.is_ok() {
            group.written = group.written.max(covers);
        }
        drop(group);
        self.grouped.notify_all();
        written
    }

    /// One journal of [`Self::journal`]'s group.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the heads stay held across each frame's write, so a save's set-aside never races one"
    )]
    fn journal_now(&self, namespace: &Mutex<Namespace>) -> io::Result<()> {
        let mut kept;
        let frames = {
            let mut namespace = namespace.lock_recover();
            kept = self.heads.lock_recover();
            Self::pending(&mut namespace, &kept)
        };
        // The namespace is let go; the documents' heads are not, so a save's set-aside never
        // races a frame's write.
        self.append(&mut kept, frames)
    }

    /// [`Self::journal`] for a caller already holding the namespace's lock: a changeset that
    /// writes its own step and journals it under the same hold.
    ///
    /// # Errors
    /// A journal could not be added to; the documents journaled before it are kept.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the heads stay held across each frame's write, so a save's set-aside never races one"
    )]
    pub fn journal_locked(&self, namespace: &mut Namespace) -> io::Result<()> {
        let mut kept = self.heads.lock_recover();
        let frames = Self::pending(namespace, &kept);
        self.append(&mut kept, frames)
    }

    /// [`Self::journal_locked`] of the one document `chunk`, about to go out: the tree's own
    /// document, which lists the chunks, journals every document, itself last.
    ///
    /// # Errors
    /// The journal could not be added to.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the heads stay held across the frame's write, so a save's set-aside never races it"
    )]
    pub fn journal_document_locked(
        &self,
        namespace: &mut Namespace,
        chunk: TreeChunk,
    ) -> io::Result<()> {
        if chunk == 0 {
            return self.journal_locked(namespace);
        }
        let mut kept = self.heads.lock_recover();
        namespace.let_go_of_intents(Some(chunk));
        let frames = Self::pending_of(namespace, &kept, chunk)
            .into_iter()
            .collect();
        self.append(&mut kept, frames)
    }

    /// The frames that carry what `namespace` changed since each document was last kept, in the
    /// order they must reach the disk: the tree's own document, which lists the chunks, last.
    /// Every change is committed to be read, so the frames hold every file action written so
    /// far, and the ones not journaled yet need no frame of their own.
    fn pending(namespace: &mut Namespace, kept: &Heads) -> Vec<Frame> {
        let _reads = tracing::trace_span!("journal.pending").entered();
        namespace.let_go_of_intents(None);
        let mut chunks = namespace.records();
        chunks.sort_by_key(|chunk| (*chunk == 0, *chunk));
        chunks
            .into_iter()
            .filter_map(|chunk| Self::pending_of(namespace, kept, chunk))
            .collect()
    }

    /// The frame that carries what `namespace` changed of document `chunk` since it was last
    /// kept, if it changed.
    fn pending_of(namespace: &mut Namespace, kept: &Heads, chunk: TreeChunk) -> Option<Frame> {
        let revision = namespace.document_revision(chunk);
        if revision.is_some() && revision == kept.revisions.get(&chunk).copied() {
            return None;
        }
        let heads = namespace.document_heads_of(chunk)?;
        let covers = namespace.document_journaled(chunk);
        let known = kept.journaled.get(&chunk).cloned().unwrap_or_default();
        if known == heads {
            return Some(Frame {
                chunk,
                heads,
                revision,
                covers,
                changes: Vec::new(),
            });
        }
        let changes = namespace
            .document_write(chunk, &known, usize::MAX)
            .map_or_else(Vec::new, |write| write.changes);
        Some(Frame {
            chunk,
            heads,
            revision,
            covers,
            changes,
        })
    }

    /// Write `intents` to the journals of the documents they were written into, in order, one
    /// write per journal.
    fn append_intents(&self, kept: &mut Heads, intents: &[Intent]) -> io::Result<()> {
        let _appends = tracing::trace_span!("journal.intents").entered();
        // Journals whose sync failed take nothing more: no write after is answered as kept.
        self.generations.check()?;
        let mut by_chunk: BTreeMap<TreeChunk, Vec<u8>> = BTreeMap::new();
        for intent in intents {
            let bytes = by_chunk.entry(intent.chunk).or_default();
            let action = serde_json::to_vec(&KeptIntent {
                action: &intent.action,
                ambient: intent.ambient.as_ref(),
            })
            .map_err(io::Error::other)?;
            let mut body = Vec::with_capacity(action.len().saturating_add(9));
            body.push(INTENT_FRAME);
            body.extend_from_slice(&intent.number.to_le_bytes());
            body.extend_from_slice(&action);
            push_frame(bytes, &body, true)?;
        }
        for (chunk, bytes) in by_chunk {
            append_bytes(&self.dir, kept, chunk, &bytes)?;
            self.unsynced.store(true, Ordering::Release);
            self.generations.wrote();
        }
        Ok(())
    }

    /// Write `frames` to their journals, in order, recording each document's heads as its frame
    /// lands. A frame that fails leaves its heads unrecorded, so the next pass writes it again.
    fn append(&self, kept: &mut Heads, frames: Vec<Frame>) -> io::Result<()> {
        self.generations.check()?;
        for frame in frames {
            if !frame.changes.is_empty() {
                let mut body = Vec::with_capacity(frame.changes.len().saturating_add(9));
                body.push(CHANGES_FRAME);
                body.extend_from_slice(&frame.covers.to_le_bytes());
                body.extend_from_slice(&frame.changes);
                let mut bytes = Vec::with_capacity(body.len().saturating_add(4));
                push_frame(&mut bytes, &body, true)?;
                append_bytes(&self.dir, kept, frame.chunk, &bytes)?;
                self.unsynced.store(true, Ordering::Release);
                self.generations.wrote();
            }
            kept.journaled.insert(frame.chunk, frame.heads);
            match frame.revision {
                Some(revision) => kept.revisions.insert(frame.chunk, revision),
                None => kept.revisions.remove(&frame.chunk),
            };
        }
        Ok(())
    }

    /// Make every journal frame this has appended so far durable, then the directory that names
    /// them: what a mount calls from its flusher and from `fsync`, after the content those frames
    /// describe is durable. One sync per file here, not per change.
    ///
    /// A sync that failed is final: after a failed `fsync`, Linux may drop the dirty pages it
    /// covered and count them clean, so syncing the same journals again would answer success
    /// for frames the disk lost. Every sync after it fails, until the journals are opened again.
    ///
    /// # Errors
    /// A journal or the directory could not be synced, now or before.
    pub fn sync(&self) -> io::Result<()> {
        self.sync_up_to(self.generations.written())
    }

    /// [`Self::sync`] for the frames up to `written`.
    pub(crate) fn sync_up_to(&self, written: u64) -> io::Result<()> {
        // A call while a sync is under way waits for it, and then syncs again unless that one
        // covered every frame up to `written`.
        self.generations.wait(written, || {
            if !self.unsynced.swap(false, Ordering::AcqRel) {
                return Ok(());
            }
            let _syncs = tracing::trace_span!("journal.sync").entered();
            self.sync_all().inspect_err(|error| {
                self.unsynced.store(true, Ordering::Release);
                self.generations.fail(error);
            })
        })
    }

    /// Whether a sync of these journals failed, each time that changes: from then on they take
    /// nothing more, and a sync answers nothing as on the disk, until they are opened again.
    #[must_use]
    pub fn sync_failed(&self) -> tokio::sync::watch::Receiver<bool> {
        self.generations.failures()
    }

    fn sync_all(&self) -> io::Result<()> {
        // The journals this process added to are synced through their open files: a copy
        // journals every few milliseconds, and opening each journal again to sync it would
        // cost what appending it did. A journal nothing added to here (one a killed process
        // left frames in) is still read from disk and synced.
        let held: Vec<(TreeChunk, std::sync::Arc<std::fs::File>)> = {
            let kept = self.heads.lock_recover();
            kept.journals
                .iter()
                .map(|(chunk, journal)| (*chunk, std::sync::Arc::clone(journal)))
                .collect()
        };
        // The syncs run outside the heads lock: a change waits for it to journal, and a copy
        // makes one every few milliseconds.
        for (chunk, journal) in &held {
            journal
                .sync_all()
                .map_err(|error| naming(&file(&self.dir, *chunk, JOURNAL), &error))?;
        }
        let held: Vec<TreeChunk> = held.into_iter().map(|(chunk, _)| chunk).collect();
        self.sync_listed(journals(&self.dir)?, &held)?;
        std::fs::File::open(&self.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|error| naming(&self.dir, &error))
    }

    /// Sync the journals the directory listed, save for those in `held` (synced through the
    /// files this process keeps open for them).
    ///
    /// A save running beside this sync sets a journal aside between the listing and here (every
    /// start saves what an earlier process journaled): its frames are synced where they went,
    /// and nothing is left to sync once that save let go of them too.
    fn sync_listed(
        &self,
        listed: Vec<(Option<TreeChunk>, PathBuf)>,
        held: &[TreeChunk],
    ) -> io::Result<()> {
        for (chunk, path) in listed {
            if chunk.is_some_and(|chunk| held.contains(&chunk)) {
                continue;
            }
            let aside = chunk.map(|chunk| file(&self.dir, chunk, SET_ASIDE));
            sync_if_present(&path).and_then(|synced| match (synced, aside) {
                (false, Some(aside)) => sync_if_present(&aside).map(drop),
                _ => Ok(()),
            })?;
        }
        Ok(())
    }

    /// Save each document of `namespace` whose journal outgrew its save [`JOURNAL_PER_SAVE`]
    /// times, whole, and let go of the journal that save covers ([`save_due`]). Each document is
    /// journaled and saved to memory under a hold of the namespace of its own, and written after:
    /// a tree of thousands of files is many documents, and a mount's request waits for one of
    /// them at most, never for the whole tree.
    ///
    /// # Errors
    /// A document could not be written; it is saved again next time, and its journal stays.
    pub fn keep(&self, namespace: &Mutex<Namespace>) -> io::Result<()> {
        let _keeping = self.keep.lock_recover();
        let chunks: Vec<TreeChunk> = {
            let namespace = namespace.lock_recover();
            let hold = keeping(&namespace);
            let _holding = hold.enter();
            namespace.records()
        }
        .into_iter()
        .filter(|chunk| *chunk != 0)
        .collect();
        let mut saved = Vec::new();
        for chunk in chunks {
            let mut namespace = namespace.lock_recover();
            let hold = keeping(&namespace);
            let _holding = hold.enter();
            let mut kept = self.heads.lock_recover();
            // What the document changed since its last frame goes into its journal first: the
            // journal set aside then holds every change up to the save. The frame holds the file
            // actions not journaled yet, which then need none of their own.
            namespace.let_go_of_intents(Some(chunk));
            let frame = Self::pending_of(&mut namespace, &kept, chunk);
            self.append(&mut kept, frame.into_iter().collect())?;
            saved.extend(self.save_if_due(&mut namespace, &mut kept, chunk)?);
            drop(kept);
            drop(namespace);
        }
        {
            // The tree's own document last, after whatever any document changed meanwhile: it
            // lists the chunks, so their frames reach the disk before it names them.
            let mut namespace = namespace.lock_recover();
            let hold = keeping(&namespace);
            let _holding = hold.enter();
            let mut kept = self.heads.lock_recover();
            let frames = Self::pending(&mut namespace, &kept);
            self.append(&mut kept, frames)?;
            saved.extend(self.save_if_due(&mut namespace, &mut kept, 0)?);
            drop(kept);
            drop(namespace);
        }
        let mut failed = None;
        for (chunk, heads, bytes) in saved {
            match tilo_files::native::atomic::write_with_mode(
                &file(&self.dir, chunk, SAVED),
                &bytes,
                0o600,
            ) {
                Ok(()) => {
                    self.heads.lock_recover().saved.insert(chunk, heads);
                    remove_or_none(&file(&self.dir, chunk, SET_ASIDE))?;
                }
                Err(error) => failed = Some(error),
            }
        }
        // What was written is read back and compared with the tree, for isolating a save that
        // claims a generation it did not write.
        if std::env::var_os("TILO_FS_KEEP_VERIFY").is_some() {
            let (live, mount) = {
                let mut namespace = namespace.lock_recover();
                (namespace.document_heads(), namespace.mount())
            };
            match KeptDocuments::open(&self.dir)
                .and_then(|(_, documents)| {
                    Namespace::from_documents_read(mount, documents).map_err(io::Error::other)
                })
                .map(|(mut reopened, _)| reopened.document_heads())
            {
                Ok(disk) if disk == live => {
                    eprintln!("kept tree matches: {} documents", live.len());
                }
                Ok(disk) => {
                    let differs: Vec<_> = live
                        .iter()
                        .filter(|(chunk, heads)| disk.get(chunk) != Some(heads))
                        .map(|(chunk, _)| *chunk)
                        .collect();
                    eprintln!(
                        "kept tree differs in {differs:?}: live {} documents, disk {}",
                        live.len(),
                        disk.len()
                    );
                }
                Err(error) => eprintln!("kept tree does not read back: {error}"),
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Whether a document journaled since its last save is due a save again ([`save_due`]):
    /// what starts a keep, rather than a clock.
    pub fn keep_due(&self) -> bool {
        self.heads
            .lock_recover()
            .journals
            .keys()
            .any(|chunk| save_due(&self.dir, *chunk).unwrap_or(false))
    }

    /// Whether a document's journal holds [`JOURNAL_MOST`] bytes: a keep is due even while the
    /// folder has changes to send, so a writer that never pauses cannot grow a journal without
    /// limit.
    pub fn journal_over_bound(&self) -> bool {
        self.heads.lock_recover().journals.keys().any(|chunk| {
            std::fs::metadata(file(&self.dir, *chunk, JOURNAL))
                .is_ok_and(|metadata| metadata.len() >= JOURNAL_MOST)
        })
    }

    /// Save document `chunk` to memory when it is due ([`save_due`]), its journal set aside for
    /// the save to replace: the document, its heads and its bytes, for the caller to write once
    /// it let go of the namespace. `kept` must already hold every frame of the document.
    fn save_if_due(
        &self,
        namespace: &mut Namespace,
        kept: &mut Heads,
        chunk: TreeChunk,
    ) -> io::Result<Option<Saved>> {
        let Some(heads) = namespace.document_heads_of(chunk) else {
            return Ok(None);
        };
        if kept.saved.get(&chunk) == Some(&heads) || !save_due(&self.dir, chunk)? {
            return Ok(None);
        }
        let Some(bytes) = namespace.save_document(chunk) else {
            return Ok(None);
        };
        // The journal is renamed, so nothing may add to it through a file opened before the
        // rename: the next change opens the new one.
        kept.journals.remove(&chunk);
        set_aside(&self.dir, chunk)?;
        kept.journaled.insert(chunk, heads.clone());
        if let Some(revision) = namespace.document_revision(chunk) {
            kept.revisions.insert(chunk, revision);
        }
        Ok(Some((chunk, heads, bytes)))
    }
}

/// The span a hold of the namespace taken to keep a document is weighed by, on the workspace
/// whose tree it keeps: the records it journals and saves under the hold say what it did.
fn keeping(namespace: &Namespace) -> tracing::Span {
    tracing::trace_span!(
        target: crate::tree_sync::HOLD_TARGET,
        "namespace.hold",
        site = "keep",
        workspace = namespace.workspace()
    )
}

/// How many times its save a document's journal may grow before the document is saved whole. A
/// save walks and rewrites the whole document now; a journal left unsaved is read and applied
/// change by change when the tree opens next. Saving whenever the journal reaches its save's
/// size walks every record again for every few files a copy writes; never saving leaves an open
/// replaying a whole copy. At this multiple a record is walked once per several times its own
/// journal, and the journal a start replays stays a small multiple of the save.
const JOURNAL_PER_SAVE: u64 = 8;

/// The most a document's journal may hold before it is saved whole whatever its save's size: a
/// writer that never pauses leaves the folder nothing to send, so its journal is saved on this
/// many bytes rather than on the idle moment. Eight mebibytes is about ten full saves of a full
/// chunk, so a start replays at most that for a record and no writer grows a journal without
/// limit.
const JOURNAL_MOST: u64 = 8 * 1024 * 1024;

/// Whether document `chunk` is saved whole again: it has no save yet, its journal holds
/// [`JOURNAL_PER_SAVE`] times as many bytes as its save, or it holds [`JOURNAL_MOST`] bytes
/// whatever its save. Saving walks the whole document, so a document saved every time it
/// changed would cost a large tree its whole size again for every few files written; once the
/// journal must outgrow the save several times over, each change is saved a bounded number of
/// times however large the document grows, and the journal a start reads stays a small multiple
/// of the save.
fn save_due(dir: &Path, chunk: TreeChunk) -> io::Result<bool> {
    let length = |kind: &str| match std::fs::metadata(file(dir, chunk, kind)) {
        Ok(metadata) => Ok(Some(metadata.len())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    let Some(saved) = length(SAVED)? else {
        return Ok(true);
    };
    let journaled = length(JOURNAL)?
        .unwrap_or(0)
        .saturating_add(length(SET_ASIDE)?.unwrap_or(0));
    Ok(journaled >= saved.saturating_mul(JOURNAL_PER_SAVE) || journaled >= JOURNAL_MOST)
}

fn file(dir: &Path, chunk: TreeChunk, kind: &str) -> PathBuf {
    dir.join(format!("{chunk}.{kind}"))
}

fn read_or_none(path: &Path) -> io::Result<Vec<u8>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// Sync the file at `path` to the disk; false when there is no such file.
fn sync_if_present(path: &Path) -> io::Result<bool> {
    match std::fs::File::open(path) {
        Ok(file) => file
            .sync_all()
            .map(|()| true)
            .map_err(|error| naming(path, &error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(naming(path, &error)),
    }
}

/// The journals in `dir` as the directory lists them, each with its chunk when its name names
/// one: what [`KeptDocuments::sync_listed`] syncs.
fn journals(dir: &Path) -> io::Result<Vec<(Option<TreeChunk>, PathBuf)>> {
    let mut listed = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension() != Some(std::ffi::OsStr::new(JOURNAL)) {
            continue;
        }
        let chunk = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(JOURNAL))
            .and_then(|number| number.strip_suffix('.'))
            .and_then(|number| number.parse::<TreeChunk>().ok());
        listed.push((chunk, path));
    }
    Ok(listed)
}

/// `error`, saying the file it happened to.
fn naming(path: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

fn remove_or_none(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Set document `chunk`'s journal aside for the save about to be written. A journal already set
/// aside (a save that failed) keeps it, with this one's frames after its own.
fn set_aside(dir: &Path, chunk: TreeChunk) -> io::Result<()> {
    let journal = file(dir, chunk, JOURNAL);
    let aside = file(dir, chunk, SET_ASIDE);
    if !aside.exists() {
        return match std::fs::rename(&journal, &aside) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let bytes = read_or_none(&journal)?;
    if !bytes.is_empty() {
        let mut out = std::fs::OpenOptions::new().append(true).open(&aside)?;
        out.write_all(&bytes)?;
    }
    remove_or_none(&journal)
}

/// A file action as a journal's frame holds it.
#[derive(serde::Serialize)]
struct KeptIntent<'a> {
    action: &'a fs_protocol::FileAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    ambient: Option<&'a tilo_actions::ActionContext>,
}

/// [`KeptIntent`], read back.
#[derive(serde::Deserialize)]
struct ReadIntent {
    action: fs_protocol::FileAction,
    #[serde(default)]
    ambient: Option<tilo_actions::ActionContext>,
}

/// Add `body` to `bytes` as one frame: its length, marked [`TYPED`] when `typed`, then it.
fn push_frame(bytes: &mut Vec<u8>, body: &[u8], typed: bool) -> io::Result<()> {
    let length = u32::try_from(body.len())
        .ok()
        .filter(|length| length & TYPED == 0)
        .ok_or_else(|| io::Error::other("changes too long for one frame"))?;
    let length = if typed { length | TYPED } else { length };
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(body);
    Ok(())
}

/// Add `frames`, whole frames, to `chunk`'s journal in one write, through the file kept open for
/// it. A write that fails drops that file, so the next append opens the journal again rather than
/// adding to one whose frame may be cut off.
fn append_bytes(dir: &Path, kept: &mut Heads, chunk: TreeChunk, frame: &[u8]) -> io::Result<()> {
    let journal = match kept.journals.entry(chunk) {
        std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::btree_map::Entry::Vacant(entry) => entry.insert(std::sync::Arc::new(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file(dir, chunk, JOURNAL))?,
        )),
    };
    let _appends = tracing::trace_span!("journal.append").entered();
    if let Err(error) = (&**journal).write_all(frame) {
        kept.journals.remove(&chunk);
        return Err(error);
    }
    Ok(())
}

/// What document `chunk`'s journal `journal` holds: the changes its frames hold, one after
/// another, the last file action they cover, and the file actions it kept. A frame cut off ends
/// them.
fn frames(chunk: TreeChunk, journal: &[u8]) -> Read {
    let mut read = Read::default();
    let mut rest = journal;
    while let Some((length, after)) = rest.split_first_chunk::<4>() {
        let length = u32::from_le_bytes(*length);
        let Some((frame, after)) = after.split_at_checked((length & !TYPED) as usize) else {
            break;
        };
        rest = after;
        if length & TYPED == 0 {
            read.changes.extend_from_slice(frame);
            continue;
        }
        let Some((&kind, body)) = frame.split_first() else {
            continue;
        };
        let Some((number, body)) = body.split_first_chunk::<8>() else {
            continue;
        };
        let number = u64::from_le_bytes(*number);
        match kind {
            CHANGES_FRAME => {
                read.changes.extend_from_slice(body);
                read.covers = read.covers.max(number);
            }
            INTENT_FRAME => match serde_json::from_slice::<ReadIntent>(body) {
                Ok(intent) => read.intents.push(Intent {
                    chunk,
                    number,
                    action: intent.action,
                    ambient: intent.ambient,
                }),
                Err(error) => {
                    tracing::warn!(%error, chunk, number, "a kept file action does not read");
                }
            },
            _ => tracing::warn!(
                chunk,
                kind,
                "a journal frame of a kind this build does not know"
            ),
        }
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::namespace::ROOT_INO;

    fn open(dir: &Path) -> (KeptDocuments, Namespace) {
        let (kept, documents) = KeptDocuments::open(dir).unwrap();
        let (mut namespace, read) = if documents.is_empty() {
            (Namespace::new("laptop").unwrap(), BTreeMap::new())
        } else {
            Namespace::from_documents_read("laptop", documents).unwrap()
        };
        kept.opened(&mut namespace, read).unwrap();
        (kept, namespace)
    }

    fn holds(namespace: &mut Namespace, name: &str) -> bool {
        namespace.lookup(ROOT_INO, name).is_some()
    }

    /// A sync of the journals that failed is final: after a failed `fsync` the disk may have
    /// dropped the frames and count their pages clean, so a sync after it that succeeds would
    /// answer for frames that are gone. The failure here is a journal the directory lists whose
    /// file cannot be synced (`/dev/null` takes no `fsync`); once it is gone, a sync could
    /// succeed again, and must not.
    #[cfg(unix)]
    #[test]
    fn a_failed_sync_of_the_journals_fails_every_sync_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, _namespace) = open(dir.path());
        let unsyncable = file(dir.path(), 999, JOURNAL);
        std::os::unix::fs::symlink("/dev/null", &unsyncable).unwrap();
        assert!(
            kept.sync().is_err(),
            "a journal that cannot be synced was synced"
        );
        std::fs::remove_file(&unsyncable).unwrap();
        assert!(
            kept.sync().is_err(),
            "a sync after a failed one answered the journals as on the disk"
        );
    }

    /// A tree kept under foundings its workspace does not derive (kept before the workspace was
    /// part of every record's derivation, which the workspace refuses, with every change built
    /// on them) opens founded again: each record stands on the founding its workspace derives
    /// alone, reads as it did, names its person on what the mount wrote, and is kept whole, so
    /// the next start reads it as it is. A record that took the derived founding in beside the
    /// old one keeps what it built on the derived one alone.
    #[test]
    fn a_tree_kept_under_foundings_its_workspace_does_not_derive_opens_founded_on_its_own() {
        use crate::namespace::MountAuthor;
        let person = tilo_actions::MemberId::person(tilo_actions::PersonId::from_root([2; 32]));
        let mount = |workspace: &str| MountAuthor::person(workspace, "laptop", person.clone());
        let dir = tempfile::tempdir().unwrap();
        {
            let (kept, documents) = KeptDocuments::open(dir.path()).unwrap();
            assert!(documents.is_empty());
            // The same tree as a derivation without the workspace founded it.
            let mut before = Namespace::new(mount("before")).unwrap();
            kept.opened(&mut before, BTreeMap::new()).unwrap();
            let folder = before.create_dir(ROOT_INO, "notes", 1).unwrap();
            before.create_file(folder, "plan.md", None, 1, 1).unwrap();
            kept.keep(&Mutex::new(before)).unwrap();
        }
        // Every record took the derived founding in too, whose containers may be the ones its
        // merge reads; the tree's own record a change built on the derived founding alone.
        let derived =
            |chunk| {
                let mut derived = automerge::AutoCommit::new();
                tilo_automerge::ApplyIncoming::apply_incoming(
                    &mut derived,
                    [fs_protocol::tree::founding(
                        "now",
                        &fs_protocol::tree::chunk_document_id(chunk),
                    )
                    .unwrap()],
                )
                .unwrap();
                derived
            };
        let mut built = None;
        for (chunk, _) in KeptDocuments::open(dir.path()).unwrap().1 {
            let path = file(dir.path(), chunk, SAVED);
            let mut kept = automerge::AutoCommit::load(&std::fs::read(&path).unwrap()).unwrap();
            let mut founded = derived(chunk);
            if chunk == 0 {
                automerge::transaction::Transactable::put(
                    &mut founded,
                    automerge::ROOT,
                    "seen",
                    "here",
                )
                .unwrap();
                built = founded.commit();
            }
            tilo_automerge::ApplyIncoming::apply_incoming(&mut kept, founded.get_changes(&[]))
                .unwrap();
            std::fs::write(&path, kept.save()).unwrap();
        }
        let built = built.unwrap();
        let (kept, documents) = KeptDocuments::open(dir.path()).unwrap();
        let (mut namespace, read) =
            Namespace::from_documents_read(mount("now"), documents).unwrap();
        assert!(read.is_empty(), "no record was read as it is kept");
        assert!(
            namespace.holds_change(0, &built),
            "what built on the derived founding stays"
        );
        kept.opened(&mut namespace, read).unwrap();
        let folder = namespace.lookup(ROOT_INO, "notes").unwrap().ino.0;
        assert!(namespace.lookup(folder, "plan.md").is_some());
        for chunk in namespace.records() {
            let founding =
                fs_protocol::tree::founding("now", &fs_protocol::tree::chunk_document_id(chunk))
                    .unwrap()
                    .hash();
            let mut doc =
                automerge::AutoCommit::load(&namespace.save_document(chunk).unwrap()).unwrap();
            for change in doc.get_changes(&[]) {
                if change.deps().is_empty() {
                    assert_eq!(change.hash(), founding, "record {chunk} stands on its own");
                } else if change.hash() != built {
                    let named =
                        tilo_actions::ActionContext::from_change_message(change.message().unwrap());
                    assert!(
                        named.and_then(|context| context.invoker).is_some(),
                        "record {chunk}'s changes name who made them"
                    );
                }
            }
        }
        let opened = namespace.document_heads();
        drop((kept, namespace));

        let (_, documents) = KeptDocuments::open(dir.path()).unwrap();
        let (mut again, read) = Namespace::from_documents_read(mount("now"), documents).unwrap();
        assert_eq!(
            read, opened,
            "the next start reads the records as they were founded"
        );
        assert_eq!(again.document_heads(), opened);
        let folder = again.lookup(ROOT_INO, "notes").unwrap().ino.0;
        assert!(again.lookup(folder, "plan.md").is_some());
    }

    /// A save that sets a journal aside between the sync listing it and opening it costs the
    /// sync nothing: the listed file is gone, and its frames went where the save put them. It
    /// failed with "No such file or directory" a few times every time a folder's sync started,
    /// which saves what it merged at once.
    #[test]
    fn a_journal_a_save_set_aside_between_the_listing_and_the_sync_is_not_missed() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        namespace
            .create_file(ROOT_INO, "written.txt", None, 1, 1)
            .unwrap();
        kept.journal_locked(&mut namespace).unwrap();
        // What the sync lists, and then what a save running beside it leaves of it.
        let listed = journals(dir.path()).unwrap();
        assert!(!listed.is_empty(), "a journal to sync");
        let mut set_aside_count = 0;
        for chunk in namespace.document_heads().into_keys() {
            if !file(dir.path(), chunk, JOURNAL).exists() {
                continue;
            }
            set_aside(dir.path(), chunk).unwrap();
            assert!(
                file(dir.path(), chunk, SET_ASIDE).exists(),
                "chunk {chunk} is set aside"
            );
            set_aside_count += 1;
        }
        assert!(set_aside_count > 0, "a journal set aside");
        kept.sync_listed(listed, &[]).expect(
            "a sync whose journals a save set aside names no missing file: the frames are in the \
             set-aside copy",
        );
    }

    /// A sync asked for while another is under way returns only once that one ended: a frame
    /// appended before it was asked may be in what the one under way took, and an `fsync`
    /// answered before then would answer for a frame a power loss can still take.
    #[test]
    fn a_sync_beside_one_under_way_returns_only_once_that_one_ended() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        kept.sync().unwrap();
        namespace
            .create_file(ROOT_INO, "written.txt", None, 1, 1)
            .unwrap();
        kept.journal_locked(&mut namespace).unwrap();
        crate::sync_hold::a_second_sync_beside_one_held("journal.sync", || kept.sync())
            .expect("the second sync");
        assert!(
            !kept.unsynced.load(Ordering::Acquire),
            "the frame is synced"
        );
    }

    /// What a process that was killed left in its journals is synced by the first sync after
    /// they open again, with nothing journaled since: the page cache held it, not the disk.
    #[test]
    fn the_first_sync_after_opening_syncs_what_a_killed_process_left() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        namespace
            .create_file(ROOT_INO, "written.txt", None, 1, 1)
            .unwrap();
        kept.journal_locked(&mut namespace).unwrap();
        drop((kept, namespace));
        let (kept, _namespace) = open(dir.path());
        assert!(
            crate::sync_hold::reaches("journal.sync", || kept.sync().unwrap()),
            "the first sync after opening synced nothing"
        );
    }

    /// A sync that fails may have lost what it covered, and a later one that succeeds says
    /// nothing of that: a frame the failed sync covered is never answered as on the disk, and
    /// nothing is journaled after it.
    #[test]
    fn a_frame_a_failed_sync_covered_is_never_answered_as_on_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        let (kept, mut namespace) = open(&tree);
        kept.sync().unwrap();
        let failed = kept.sync_failed();
        namespace
            .create_file(ROOT_INO, "written.txt", None, 1, 1)
            .unwrap();
        kept.journal_locked(&mut namespace).unwrap();
        // The directory goes from under the sync, which then cannot list or sync it.
        std::fs::rename(&tree, dir.path().join("moved")).unwrap();
        assert!(kept.sync().is_err(), "the sync fails");
        std::fs::rename(dir.path().join("moved"), &tree).unwrap();
        assert!(*failed.borrow(), "the failure is told");
        assert!(
            kept.sync().is_err(),
            "a frame a failed sync covered was answered as on the disk once a later sync succeeded"
        );
        namespace
            .create_file(ROOT_INO, "after.txt", None, 1, 1)
            .unwrap();
        assert!(
            kept.journal_locked(&mut namespace).is_err(),
            "a change after a failed sync was journaled"
        );
    }

    /// Syncing while saves set journals aside never fails: a save renames a journal between
    /// the sync listing it and opening it, which failed with "No such file or directory" a few
    /// times every time a folder's sync started (it saves what it merged at once).
    #[test]
    fn a_sync_beside_saves_never_misses_a_journal() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, namespace) = open(dir.path());
        let namespace = Mutex::new(namespace);
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let syncing = scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    kept.unsynced.store(true, Ordering::Release);
                    kept.sync()?;
                }
                io::Result::Ok(())
            });
            for n in 0..6_000 {
                let mut locked = namespace.lock_recover();
                locked
                    .create_file(ROOT_INO, format!("file-{n}.txt"), None, 1, 1)
                    .unwrap();
                kept.journal_locked(&mut locked).unwrap();
                drop(locked);
                if n % 25 == 0 {
                    kept.keep(&namespace).unwrap();
                }
            }
            done.store(true, Ordering::Release);
            syncing
                .join()
                .unwrap()
                .expect("a sync beside the saves failed");
        });
    }

    /// Files closed from many threads at once journal in groups: each close answers only once
    /// its change is in the journal, and a close that comes while another's frames are written
    /// shares the next write with the closes beside it.
    #[test]
    fn closes_at_once_share_their_journal_writes_and_each_is_kept() {
        const THREADS: usize = 8;
        const EACH: usize = 150;
        let dir = tempfile::tempdir().unwrap();
        let (kept, namespace) = open(dir.path());
        let namespace = Mutex::new(namespace);
        // The frames every journal holds.
        let frames = || {
            journals(dir.path())
                .unwrap()
                .into_iter()
                .map(|(_, path)| {
                    let bytes = read_or_none(&path).unwrap();
                    let (mut count, mut rest) = (0_usize, bytes.as_slice());
                    while let Some((length, after)) = rest.split_first_chunk::<4>() {
                        let length = u32::from_le_bytes(*length) & !TYPED;
                        rest = after.get(length as usize..).unwrap();
                        count += 1;
                    }
                    count
                })
                .sum::<usize>()
        };
        let before = frames();
        std::thread::scope(|scope| {
            for thread in 0..THREADS {
                let (kept, namespace, dir) = (&kept, &namespace, dir.path());
                scope.spawn(move || {
                    for n in 0..EACH {
                        let name = format!("file-{thread}-{n}.txt");
                        namespace
                            .lock_recover()
                            .create_file(ROOT_INO, &name, None, 1, 1)
                            .unwrap();
                        kept.journal_changes(namespace).unwrap();
                        // Answered: the journals on disk hold it, whatever the other threads do.
                        if n % 50 == 49 {
                            let (_, documents) = KeptDocuments::open(dir).unwrap();
                            let (mut again, _) =
                                Namespace::from_documents_read("laptop", documents).unwrap();
                            assert!(holds(&mut again, &name), "{name} was not journaled");
                        }
                    }
                });
            }
        });
        let written = frames().saturating_sub(before);
        assert!(
            written < THREADS * EACH,
            "{written} frames for {} closes: none shared a write",
            THREADS * EACH
        );
        let heads = namespace.lock_recover().document_heads();
        drop((kept, namespace));
        let (_, mut again) = open(dir.path());
        assert_eq!(again.document_heads(), heads);
    }

    /// Thousands of files written, the process killed without a save since the first: every
    /// file journaled is there when it starts again.
    #[test]
    fn every_change_journaled_outlives_a_kill_without_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        for n in 0..2_500 {
            namespace
                .create_file(ROOT_INO, format!("file-{n}.txt"), None, 1, 1)
                .unwrap();
            kept.journal_locked(&mut namespace).unwrap();
        }
        let heads = namespace.document_heads();
        assert!(heads.len() > 2, "the files fill more than one chunk");
        drop((kept, namespace));

        let (_, mut again) = open(dir.path());
        assert_eq!(again.document_heads(), heads);
        for n in [0, 1_023, 1_024, 2_499] {
            assert!(holds(&mut again, &format!("file-{n}.txt")), "file-{n}.txt");
        }
    }

    /// The tree's own document is journaled after the chunks it lists: a process that ends
    /// between the two comes back with a chunk not listed yet, never with a tree listing a chunk
    /// whose nodes it lost.
    #[test]
    fn a_new_chunk_is_journaled_before_the_tree_that_lists_it() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, namespace) = open(dir.path());
        // A save covers what opening journaled and lets go of the journals opened for it, so
        // the tree's journal is opened fresh below, where the test has made it unwritable.
        let shared = Mutex::new(namespace);
        kept.keep(&shared).unwrap();
        let mut namespace = shared.into_inner().unwrap();
        let before = namespace.document_heads().len();
        let mut n = 0;
        while namespace.document_heads().len() == before {
            namespace
                .create_file(ROOT_INO, format!("file-{n}.txt"), None, 1, 1)
                .unwrap();
            n += 1;
        }
        let new: Vec<TreeChunk> = namespace
            .document_heads()
            .into_keys()
            .filter(|chunk| *chunk != 0)
            .collect();
        // The tree's own journal cannot be written: the process ends there.
        let tree = file(dir.path(), 0, JOURNAL);
        let _ = std::fs::remove_file(&tree);
        std::fs::create_dir(&tree).unwrap();
        assert!(kept.journal_locked(&mut namespace).is_err());
        for chunk in new {
            let journal = std::fs::metadata(file(dir.path(), chunk, JOURNAL));
            assert!(
                journal.is_ok_and(|journal| journal.len() > 0),
                "chunk {chunk} is journaled before the tree's own document"
            );
        }
    }

    /// A save replaces the journal it covers; changes after it journal again, and a kill
    /// between setting the journal aside and the save landing loses nothing.
    #[test]
    fn a_save_takes_the_journals_place_and_a_kill_mid_save_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        namespace
            .create_file(ROOT_INO, "before.txt", None, 1, 1)
            .unwrap();
        kept.journal_locked(&mut namespace).unwrap();
        let shared = Mutex::new(namespace);
        kept.keep(&shared).unwrap();
        assert!(!file(dir.path(), 0, JOURNAL).exists());
        assert!(!file(dir.path(), 0, SET_ASIDE).exists());
        let mut namespace = shared.into_inner().unwrap();
        namespace
            .create_file(ROOT_INO, "after.txt", None, 1, 1)
            .unwrap();
        kept.journal_locked(&mut namespace).unwrap();

        // Killed with a journal set aside and its save never written.
        for chunk in namespace.document_heads().into_keys() {
            set_aside(dir.path(), chunk).unwrap();
        }
        namespace
            .create_file(ROOT_INO, "during.txt", None, 1, 1)
            .unwrap();
        kept.journal_locked(&mut namespace).unwrap();
        let heads = namespace.document_heads();
        drop((kept, namespace));

        let (_, mut again) = open(dir.path());
        for name in ["before.txt", "after.txt", "during.txt"] {
            assert!(holds(&mut again, name), "{name}");
        }
        assert_eq!(again.document_heads(), heads);
    }

    /// A directory full of files, journaled and saved, opens again as the same tree: what a
    /// stopped daemon must come back to.
    #[test]
    fn a_folder_of_files_saved_and_reopened_holds_every_one() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        let folder = namespace
            .create_dir(ROOT_INO, "in", 1)
            .expect("make the folder");
        for n in 0..300 {
            namespace
                .create_file(folder, format!("f{n:07}"), None, 1, 1)
                .unwrap();
            kept.journal_locked(&mut namespace).unwrap();
        }
        kept.keep(&Mutex::new(namespace)).unwrap();
        drop(kept);

        let (_, documents) = KeptDocuments::open(dir.path()).unwrap();
        let (mut again, _) = Namespace::from_documents_read("reader", documents).unwrap();
        let folder = again
            .lookup(ROOT_INO, "in")
            .expect("the folder is back")
            .ino
            .0;
        assert_eq!(
            again.readdir(folder).map(|entries| entries.len()),
            Some(302)
        );
    }

    /// A document is saved whole again only once its journal outgrew its save several times
    /// over: a file written into a large folder adds a frame and no walk of the folder, a journal
    /// holding four times its save is not yet worth that walk, and every file journaled meanwhile
    /// is there after a restart.
    #[test]
    fn a_document_is_saved_again_once_its_journal_outgrew_its_save_eight_times() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        let folder = namespace.create_dir(ROOT_INO, "in", 1).unwrap();
        for n in 0..100 {
            namespace
                .create_file(folder, format!("f{n:07}"), None, 1, 1)
                .unwrap();
        }
        let shared = Mutex::new(namespace);
        kept.keep(&shared).unwrap();
        let saves = |dir: &Path| -> BTreeMap<TreeChunk, u64> {
            std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|entry| {
                    let path = entry.unwrap().path();
                    let chunk = path.file_name()?.to_str()?.strip_suffix(".automerge")?;
                    Some((chunk.parse().ok()?, std::fs::metadata(&path).ok()?.len()))
                })
                .collect()
        };
        let first = saves(dir.path());
        assert!(!first.is_empty());

        // One more file: journaled, and no document is saved again for it.
        shared
            .lock_recover()
            .create_file(folder, "one-more", None, 1, 1)
            .unwrap();
        kept.keep(&shared).unwrap();
        assert_eq!(saves(dir.path()), first, "one file saves no document whole");
        let journaled: Vec<TreeChunk> = first
            .keys()
            .copied()
            .filter(|chunk| file(dir.path(), *chunk, JOURNAL).exists())
            .collect();
        assert_eq!(journaled.len(), 1, "the folder's chunk holds the journal");
        let chunk = journaled[0];
        let journaled_bytes = || {
            std::fs::metadata(file(dir.path(), chunk, JOURNAL)).map_or(0, |journal| journal.len())
        };

        // Files enough that the journal holds four times its save: still no walk of the
        // document, and the journal keeps every file written.
        let four_times = std::fs::metadata(file(dir.path(), chunk, SAVED))
            .unwrap()
            .len()
            .saturating_mul(4);
        let mut n = 0;
        while journaled_bytes() < four_times {
            shared
                .lock_recover()
                .create_file(folder, format!("g{n:07}"), None, 1, 1)
                .unwrap();
            kept.journal_changes(&shared).unwrap();
            n += 1;
        }
        kept.keep(&shared).unwrap();
        assert_eq!(
            saves(dir.path()),
            first,
            "four times its save is not yet worth walking the document"
        );

        // Files enough that the journal outgrows its save eight times: that document is saved,
        // and its journal goes.
        let eight_times = std::fs::metadata(file(dir.path(), chunk, SAVED))
            .unwrap()
            .len()
            .saturating_mul(JOURNAL_PER_SAVE);
        while journaled_bytes() < eight_times {
            shared
                .lock_recover()
                .create_file(folder, format!("h{n:07}"), None, 1, 1)
                .unwrap();
            kept.journal_changes(&shared).unwrap();
            n += 1;
        }
        kept.keep(&shared).unwrap();
        assert!(
            !file(dir.path(), chunk, JOURNAL).exists() && saves(dir.path())[&chunk] > first[&chunk],
            "the document whose journal outgrew its save eight times is saved again"
        );
        let heads = shared.lock_recover().document_heads();
        drop((kept, shared));

        let (_, mut again) = open(dir.path());
        assert_eq!(again.document_heads(), heads);
        let folder = again.lookup(ROOT_INO, "in").unwrap().ino.0;
        assert_eq!(
            again.readdir(folder).map(|entries| entries.len()),
            Some(100 + 1 + n + 2)
        );
    }

    /// Over a copy of two thousand files, the whole-document bytes a tree keeps writing stay a
    /// small multiple of what the tree ends up holding, not one walk of a chunk per save-sized
    /// stretch of journal it writes: with a record saved only once its journal outgrew its save
    /// [`JOURNAL_PER_SAVE`] times, the change bytes written bound the saves.
    #[test]
    fn the_bytes_a_copy_saves_stay_a_small_multiple_of_what_the_tree_holds() {
        const FILES: usize = 2_000;
        const BATCH: usize = 40;
        type Snapshot = BTreeMap<TreeChunk, (u64, std::time::SystemTime)>;
        fn snapshot(dir: &Path) -> Snapshot {
            std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|entry| {
                    let path = entry.unwrap().path();
                    let chunk = path.file_name()?.to_str()?.strip_suffix(".automerge")?;
                    let metadata = std::fs::metadata(&path).ok()?;
                    Some((
                        chunk.parse().ok()?,
                        (metadata.len(), metadata.modified().ok()?),
                    ))
                })
                .collect()
        }
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        let folder = namespace.create_dir(ROOT_INO, "copy", 1).unwrap();
        let shared = Mutex::new(namespace);
        let (mut saves, mut written) = (0_u64, 0_u64);
        let mut before = Snapshot::new();
        for n in 0..FILES {
            shared
                .lock_recover()
                .create_file(folder, format!("f{n:07}"), None, 1, 1)
                .unwrap();
            if n % BATCH == BATCH - 1 {
                kept.journal_changes(&shared).unwrap();
                kept.keep(&shared).unwrap();
                let now = snapshot(dir.path());
                for (chunk, (len, modified)) in &now {
                    if before.get(chunk) != Some(&(*len, *modified)) {
                        saves = saves.saturating_add(1);
                        written = written.saturating_add(*len);
                    }
                }
                before = now;
            }
        }
        let holds: u64 = before.values().map(|(len, _)| *len).sum();
        assert!(
            written <= holds.saturating_mul(3).saturating_add(8 * 1024),
            "the copy wrote {written} bytes of saves for a tree that holds {holds} in {saves} saves"
        );
        assert!(
            saves <= 32,
            "the copy walked a document whole {saves} times for {FILES} files"
        );
        let heads = shared.lock_recover().document_heads();
        drop((kept, shared));

        // Killed with the copy in a journal: the same heads and contents come back.
        let (_, mut again) = open(dir.path());
        assert_eq!(again.document_heads(), heads);
        let folder = again.lookup(ROOT_INO, "copy").unwrap().ino.0;
        assert_eq!(
            again.readdir(folder).map(|entries| entries.len()),
            Some(FILES + 2)
        );
    }

    /// Where each record stood at the workspace is kept beside the documents and reads back as
    /// it was written: what a restarted holder asks each record's changes since, instead of
    /// reading everything the workspace holds of it again.
    #[test]
    fn where_a_record_stood_reads_back_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        namespace
            .create_file(ROOT_INO, "kept.txt", None, 1, 1)
            .unwrap();
        kept.journal_locked(&mut namespace).unwrap();
        let stood: BTreeMap<TreeChunk, Vec<[u8; 32]>> = namespace
            .document_heads()
            .into_iter()
            .map(|(chunk, heads)| (chunk, heads.into_iter().map(|head| head.0).collect()))
            .collect();
        assert!(stood.values().any(|heads| !heads.is_empty()), "{stood:?}");
        kept.keep_records(&stood).unwrap();
        drop(kept);

        let (again, _) = KeptDocuments::open(dir.path()).unwrap();
        assert_eq!(again.records().unwrap(), stood);
        // And what is not a record line is no place at all rather than a start refused.
        std::fs::write(dir.path().join(RECORDS), "not a number\n").unwrap();
        assert!(again.records().is_err());
    }

    /// A file trashed and journaled as its action alone, the process then killed before, while
    /// or after the change holding the trash reached its journal: the trash is done once, never
    /// twice, and restoring the file puts it back in the folder it was trashed from. A trash
    /// written again over one a change holds would note the trash as where the file was.
    #[test]
    fn a_trash_kept_as_its_action_is_done_once_whenever_the_process_ends() {
        #[derive(Clone, Copy, Debug)]
        /// When the process ends: before the change holding the trash is journaled, while it
        /// is written, or after.
        enum Killed {
            Before,
            Midway,
            After,
        }
        for killed in [Killed::Before, Killed::Midway, Killed::After] {
            let dir = tempfile::tempdir().unwrap();
            let (kept, namespace) = open(dir.path());
            let namespace = Mutex::new(namespace);
            let (letter, chunk) = {
                let mut namespace = namespace.lock_recover();
                let folder = namespace.create_dir(ROOT_INO, "drafts", 1).unwrap();
                let file = namespace
                    .create_file(folder, "letter.txt", None, 1, 1)
                    .unwrap();
                kept.journal_locked(&mut namespace).unwrap();
                let id = namespace.id_for_ino(file).unwrap().to_owned();
                let chunk = namespace.document_id_for(file).unwrap().chunk();
                let removed = namespace.remove(file);
                drop(namespace);
                assert!(removed);
                (id, chunk)
            };
            // The trash is on disk as its action, as a close answers.
            kept.journal(&namespace, None).unwrap();
            let journal = file(dir.path(), chunk, JOURNAL);
            let before = std::fs::metadata(&journal).unwrap().len();
            match killed {
                Killed::Before => {}
                Killed::Midway | Killed::After => {
                    kept.journal_locked(&mut namespace.lock_recover()).unwrap();
                    let after = std::fs::metadata(&journal).unwrap().len();
                    assert!(after > before, "the change holding the trash is journaled");
                    if matches!(killed, Killed::Midway) {
                        let cut = std::fs::OpenOptions::new()
                            .write(true)
                            .open(&journal)
                            .unwrap();
                        cut.set_len(after - 3).unwrap();
                    }
                }
            }
            drop((kept, namespace));

            let (_, mut again) = open(dir.path());
            let folder = again.lookup(ROOT_INO, "drafts").unwrap().ino.0;
            assert!(
                again.lookup(folder, "letter.txt").is_none(),
                "{killed:?}: the trash outlived the kill"
            );
            assert!(
                again.restore(&letter),
                "{killed:?}: the file is in the trash"
            );
            assert!(
                again.lookup(folder, "letter.txt").is_some(),
                "{killed:?}: restoring puts the file back where it was trashed from"
            );
        }
    }

    /// Hundreds of files made in one go are kept as their actions as each is made, and become a
    /// change or two per document, not a change each: a copy's window of files is one change.
    #[test]
    fn a_burst_of_files_is_a_change_or_two_per_document() {
        const FILES: usize = 1_000;
        let dir = tempfile::tempdir().unwrap();
        let (kept, namespace) = open(dir.path());
        let namespace = Mutex::new(namespace);
        let changes = |namespace: &Mutex<Namespace>| -> BTreeMap<TreeChunk, usize> {
            let mut namespace = namespace.lock_recover();
            namespace
                .records()
                .into_iter()
                .map(|chunk| {
                    let saved = namespace.save_document(chunk).unwrap();
                    let mut doc = automerge::AutoCommit::load(&saved).unwrap();
                    (chunk, doc.get_changes(&[]).len())
                })
                .collect()
        };
        let before = changes(&namespace);
        for n in 0..FILES {
            {
                let mut locked = namespace.lock_recover();
                let ino = locked
                    .create_file(ROOT_INO, format!("file-{n}.txt"), None, 0, 1)
                    .unwrap();
                let set = locked.set_content(ino, None, 10, 2);
                drop(locked);
                assert!(set);
            }
            kept.journal(&namespace, None).unwrap();
        }
        kept.journal_locked(&mut namespace.lock_recover()).unwrap();
        let bound = FILES.div_ceil(fs_protocol::tree::CHUNK_NODES) + 1;
        for (chunk, count) in changes(&namespace) {
            let made = count - before.get(&chunk).copied().unwrap_or(0);
            assert!(
                made <= bound,
                "{FILES} files made {made} changes of document {chunk}, at most {bound}"
            );
        }
        let heads = namespace.lock_recover().document_heads();
        drop((kept, namespace));
        let (_, mut again) = open(dir.path());
        assert_eq!(again.document_heads(), heads);
    }

    /// The bytes `byte` names, as a version's hash.
    fn version(byte: u8) -> iroh_blobs::Hash {
        iroh_blobs::Hash::from([byte; 32])
    }

    /// The folder `copied`, made and journaled.
    fn kept_folder(kept: &KeptDocuments, namespace: &Mutex<Namespace>) -> u64 {
        let mut locked = namespace.lock_recover();
        let folder = locked.create_dir(ROOT_INO, "copied", 1).unwrap();
        kept.journal_locked(&mut locked).unwrap();
        drop(locked);
        folder
    }

    /// Make the file `name` in `folder` as a copy does, its create held open, and close it with
    /// `size` bytes of `content`, answered as a mount answers a close: once the journal keeps it.
    fn close_copied(
        kept: &KeptDocuments,
        namespace: &Mutex<Namespace>,
        (folder, name): (u64, &str),
        (content, size): (iroh_blobs::Hash, u64),
    ) {
        {
            let mut locked = namespace.lock_recover();
            let (ino, _) = locked
                .create_file_with_mode(folder, name, 0o644, 2)
                .unwrap();
            let set = locked.set_content(ino, Some(&content), size, 3);
            drop(locked);
            assert!(set);
        }
        kept.journal(namespace, None).unwrap();
        assert!(
            namespace.lock_recover().holds_closed(),
            "the close of {name} is answered before its record is written"
        );
    }

    /// A close answered before its record is written, then a later action of the same record
    /// saved as a change: that change says it covers every file action up to its own, which
    /// comes after the close's, so a start writes none of them again. The close reaches its record
    /// first, and a restart holds the closed file with its content and the later action.
    #[test]
    fn a_close_answered_before_its_record_is_written_outlives_a_later_change_saved() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, namespace) = open(dir.path());
        let namespace = Mutex::new(namespace);
        let folder = kept_folder(&kept, &namespace);
        close_copied(&kept, &namespace, (folder, "first"), (version(7), 5));
        {
            let mut locked = namespace.lock_recover();
            locked.create_dir(folder, "later", 4).unwrap();
            kept.journal_locked(&mut locked).unwrap();
            drop(locked);
        }
        drop((kept, namespace));

        let (_, mut again) = open(dir.path());
        let folder = again.lookup(ROOT_INO, "copied").unwrap().ino.0;
        let first = again
            .lookup(folder, "first")
            .expect("the close outlived a later change saved over it");
        assert_eq!(first.size, 5);
        assert_eq!(again.hash_for(first.ino.0), Some(version(7)));
        assert!(again.lookup(folder, "later").is_some());
    }

    /// A process killed after a close was answered and before anything wrote its record: the
    /// journal's action for it makes the same file, with its content, as the next start opens.
    #[test]
    fn a_close_answered_and_killed_before_its_record_is_written_comes_back_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, namespace) = open(dir.path());
        let namespace = Mutex::new(namespace);
        let folder = kept_folder(&kept, &namespace);
        for (n, name) in ["a", "b", "c"].into_iter().enumerate() {
            let byte = u8::try_from(n).unwrap() + 1;
            close_copied(
                &kept,
                &namespace,
                (folder, name),
                (version(byte), u64::from(byte)),
            );
        }
        // The nodes as the closes made them, read without writing any record.
        let made: Vec<String> = {
            let mut locked = namespace.lock_recover();
            ["a", "b", "c"]
                .into_iter()
                .map(|name| {
                    let ino = locked.lookup(folder, name).unwrap().ino.0;
                    locked.id_for_ino(ino).unwrap().to_owned()
                })
                .collect()
        };
        assert!(namespace.lock_recover().holds_closed());
        drop((kept, namespace));

        let (_, mut again) = open(dir.path());
        let folder = again.lookup(ROOT_INO, "copied").unwrap().ino.0;
        for (n, name) in ["a", "b", "c"].into_iter().enumerate() {
            let byte = u8::try_from(n).unwrap() + 1;
            let file = again
                .lookup(folder, name)
                .unwrap_or_else(|| panic!("{name} outlived the kill"));
            assert_eq!(file.size, u64::from(byte));
            assert_eq!(again.hash_for(file.ino.0), Some(version(byte)));
            assert_eq!(
                again.id_for_ino(file.ino.0),
                made.get(n).map(String::as_str),
                "{name} is the node its close made"
            );
        }
    }

    /// A peer's records merged in while a closed file waits for its record: the file is written
    /// first, the merge takes the peer's file in beside it, both outlive a restart, and the peer
    /// gets the closed file from what this namespace sends.
    #[test]
    fn a_merge_while_a_close_waits_for_its_record_keeps_both_sides() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, namespace) = open(dir.path());
        let namespace = Mutex::new(namespace);
        let folder = kept_folder(&kept, &namespace);
        let mut peer = Namespace::from_bytes("peer", &namespace.lock_recover().save()).unwrap();
        close_copied(&kept, &namespace, (folder, "ours"), (version(1), 10));
        let peer_folder = peer.lookup(ROOT_INO, "copied").unwrap().ino.0;
        peer.create_file(peer_folder, "theirs", Some(&version(2)), 20, 5)
            .unwrap();
        let theirs: Vec<(TreeChunk, Vec<u8>)> = peer
            .document_writes(&BTreeMap::new())
            .into_iter()
            .map(|write| (write.chunk, write.changes))
            .collect();
        {
            let mut locked = namespace.lock_recover();
            locked.take_documents(theirs).unwrap();
            assert!(
                !locked.holds_closed(),
                "the merge wrote the closed file first"
            );
            for (name, size) in [("ours", 10), ("theirs", 20)] {
                assert_eq!(locked.lookup(folder, name).unwrap().size, size, "{name}");
            }
            kept.journal_locked(&mut locked).unwrap();
            let ours: Vec<(TreeChunk, Vec<u8>)> = locked
                .document_writes(&BTreeMap::new())
                .into_iter()
                .map(|write| (write.chunk, write.changes))
                .collect();
            drop(locked);
            peer.take_documents(ours).unwrap();
        }
        let sent = peer
            .lookup(peer_folder, "ours")
            .expect("the peer gets ours");
        assert_eq!(peer.hash_for(sent.ino.0), Some(version(1)));
        drop((kept, namespace));

        let (_, mut again) = open(dir.path());
        let folder = again.lookup(ROOT_INO, "copied").unwrap().ino.0;
        for (name, size) in [("ours", 10), ("theirs", 20)] {
            assert_eq!(again.lookup(folder, name).unwrap().size, size, "{name}");
        }
    }

    /// A frame cut off as the process was killed while adding it costs that frame alone.
    #[test]
    fn a_frame_cut_off_costs_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, mut namespace) = open(dir.path());
        namespace
            .create_file(ROOT_INO, "whole.txt", None, 1, 1)
            .unwrap();
        kept.journal_locked(&mut namespace).unwrap();
        for chunk in namespace.document_heads().into_keys() {
            let journal = file(dir.path(), chunk, JOURNAL);
            if journal.exists() {
                let mut out = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&journal)
                    .unwrap();
                out.write_all(&[200, 0, 0, 0, 1, 2, 3]).unwrap();
            }
        }
        drop((kept, namespace));

        let (_, mut again) = open(dir.path());
        assert!(holds(&mut again, "whole.txt"));
    }
}
