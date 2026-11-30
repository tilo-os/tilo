//! The clipboard's history: recording what is copied, publishing it to the
//! person's device panel, and pasting a chosen copy back into the app in
//! front.
//!
//! What the person copies continues on their other devices through this
//! device's daemon ([`remote`]): the session shares each copy with it and
//! reads what their other devices offered from it, so a copy made on one of
//! their devices is there on the next.
//!
//! A copy is kept as one format's bytes, content-addressed, and written
//! through the device's settings document, so it survives the session: what
//! the person pinned is still there tomorrow, and nothing lives in a file
//! format of the clipboard's own.
//!
//! What was copied is personal, so the copies are published as a reading of
//! the clipboard's own service that only granted callers read: the panel
//! that lists them, and the session's own surfaces. Any other app, script or
//! agent is refused it as it is refused an action it has no grant for.
//!
//! Reading a selection never holds up the loop: the app that owns it answers
//! when it gets round to it, so a copy is taken as its bytes arrive
//! ([`Compositor::pull_selection`]). Neither does pasting: the copy goes onto
//! the clipboard and the app in front is told to paste with its own chord,
//! so every app pastes the way it expects (a terminal with Ctrl+Shift+V).

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use std::path::Path;

use serde_json::{Map, Value};
use settings_store::clipboard_history::{ENABLED, HISTORY, StoredCopy, StoredHistory};
use settings_store::paste_shortcut::{self, PasteShortcut};
use tilo_actions::{ActionOutput, ApiError, ResourceSpec};
use tilo_compositor::clipboard_history::{
    Copy, History, Pull, Pulled, TEXT_MIME, is_secret, kept_mime,
};
use tilo_compositor::{Compositor, InputEvent, Selection};

use crate::hosted::ClipboardCopy;
use tilo_app_host::clipboard_continuity::RemoteCopy;
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_ui_base::dnd::CopiedFiles;

pub(crate) mod paste;
mod remote;
mod surface;
use crate::controls::CLIPBOARD_RESOURCE;
use crate::i18n::t;
use remote::Remote;
pub(crate) use surface::SurfaceClipboard;

/// The clipboard's history and the read of the selection filling it.
pub(crate) struct Clipboard {
    history: RefCell<History>,
    /// The selection read in flight: the change it was started for, what it offered, and the bytes
    /// so far.
    reading: RefCell<Option<Reading>>,
    /// The selection change the history last looked at.
    seen: Cell<u64>,
    /// Whether what is on the clipboard now is marked secret: a password copied from the vault,
    /// which the history keeps none of and nobody reads back but the app it is pasted into.
    secret: Cell<bool>,
    /// When what the session itself put on the clipboard comes back off it,
    /// when it does: an invitation's link is a credential, and stays there
    /// only long enough to be pasted to the person it is for.
    kept_until: Cell<Option<Instant>>,
    /// Copies quick settings chose, waiting for the loop that has the compositor.
    asks: RefCell<Vec<Ask>>,
    /// Moves whenever what the history keeps changed: what a reader of its reading knows it has to
    /// read again.
    generation: Cell<u64>,
    /// The files the selection holds, when what was copied last is a list of files: what a paste
    /// into a folder takes.
    files: RefCell<Option<CopiedFiles>>,
    /// The paste of files in flight, on its own thread, or the paste a session that stopped left
    /// behind to be undone.
    paste: RefCell<Option<paste::Paste>>,
    /// Whether what was copied here since the last share still has to be offered to the person's
    /// other devices. Shared with the thread that shares it, which puts it back when the daemon
    /// could not be asked.
    unshared: Arc<AtomicBool>,
    /// When the copies the person's other devices offer were last read. The daemon reads them for
    /// this session, so they are taken a few times a second rather than every turn of the loop,
    /// and at once when something was copied here.
    synced_at: Cell<Option<Instant>>,
    /// This session's link to its device daemon for the clipboard, when it has one: what shares a
    /// copy and reads the copies another device offers.
    remote: RefCell<Option<Remote>>,
    /// What wakes the session's loop when a paste on its own thread is over.
    wake: tilo_service::Wake,
    /// The clipboard the session's own surfaces copy to and paste from.
    shell: SurfaceClipboard,
    /// The devices this one shares the person's keyboard and pointer with: what they copy is put on
    /// the clipboard here as it arrives.
    partners: RefCell<BTreeSet<String>>,
    /// Whether the newest copy waits to be put on the clipboard.
    place: Cell<bool>,
    /// The copy of another device's put on the clipboard last.
    placed: Cell<Option<[u8; 32]>>,
}

/// One read of the selection.
struct Reading {
    change: u64,
    /// What the selection offered when the read started: a copy is judged by every format it
    /// offered, so a secret marker is seen.
    mimes: Vec<String>,
    pull: Pull,
}

/// What the history's resource and the roles beside it asked of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// Put a copy back on the clipboard and paste it into the app in front.
    Paste(String),
    /// Put `text` on the clipboard for the person to paste somewhere else. A credential stays
    /// only as long as `kept_for` says, and is no copy of the person's; anything else is.
    Copy {
        text: String,
        kept_for: Option<Duration>,
    },
}

impl crate::platform::clipboard::Clipboard for Clipboard {
    fn copy(&self, text: String, kept_for: Duration) {
        self.ask(Ask::Copy {
            text,
            kept_for: Some(kept_for),
        });
    }
}

impl Clipboard {
    /// The history this device kept, newest first.
    pub(crate) fn new(wake: tilo_service::Wake) -> Self {
        let mut history = History::default();
        if ENABLED.get() {
            history.restore(HISTORY.get().kept().into_iter().filter_map(copy_of));
        }
        Self {
            history: RefCell::new(history),
            reading: RefCell::new(None),
            seen: Cell::new(0),
            secret: Cell::new(false),
            kept_until: Cell::new(None),
            asks: RefCell::new(Vec::new()),
            generation: Cell::new(0),
            files: RefCell::new(None),
            // A paste the last session was in the middle of is undone here.
            paste: RefCell::new(paste::Paste::unfinished(&wake)),
            unshared: Arc::new(AtomicBool::new(true)),
            synced_at: Cell::new(None),
            remote: RefCell::default(),
            shell: SurfaceClipboard::new(wake.clone()),
            wake,
            partners: RefCell::default(),
            place: Cell::new(false),
            placed: Cell::new(None),
        }
    }

    /// The clipboard the session's own surfaces copy to and paste from: this one.
    pub(crate) fn shell(&self) -> SurfaceClipboard {
        self.shell.clone()
    }

    /// Take the selection as the apps set it: start reading what it offers,
    /// and keep a copy once its bytes are all here.
    pub(crate) fn follow(&self, compositor: &mut Compositor) {
        self.take_back_when_due(compositor);
        // Never over a copy still being read: what an app copied here is newer.
        if self.reading.borrow().is_none()
            && compositor.selection_changes(Selection::Clipboard) == self.seen.get()
            && self.place.take()
        {
            self.place_newest(compositor);
        }
        let change = compositor.selection_changes(Selection::Clipboard);
        self.shell.moved(change);
        self.finish_reading();
        if self.reading.borrow().is_some() {
            return;
        }
        if change == self.seen.get() {
            return;
        }
        let mimes = compositor.selection_formats(Selection::Clipboard);
        self.secret.set(is_secret(&mimes));
        let Some(mime) = kept_mime(&mimes) else {
            self.seen.set(change);
            self.shell.read(change, None);
            // A secret or unkeepable copy takes the files with it: a paste must not paste what the
            // person copied before it.
            self.files.take();
            return;
        };
        match compositor.pull_selection(Selection::Clipboard, mime) {
            Ok(pull) => {
                *self.reading.borrow_mut() = Some(Reading {
                    change,
                    mimes,
                    pull,
                });
            }
            Err(error) => {
                tracing::warn!(%error, "the selection could not be read");
                self.seen.set(change);
                self.shell.read(change, None);
            }
        }
    }

    /// Follow the person's keyboard and pointer: when they arrive here, what was copied last on any
    /// of their devices goes on this clipboard, and so does what the devices sharing them copy from
    /// then on.
    /// `arrived` says they arrived here since the last pass, and `partners` names the devices they
    /// move between with this one.
    pub(crate) fn follow_control(&self, arrived: bool, partners: &BTreeSet<String>) {
        if *self.partners.borrow() != *partners {
            self.partners.replace(partners.clone());
        }
        if arrived {
            self.place.set(true);
            // What the device they came from copied just before is read now, not on the next turn.
            self.synced_at.set(None);
            (self.wake)();
        }
    }

    /// Put the newest copy of the history on the clipboard when another device made it and it is
    /// not there yet: a copy made here is on the clipboard already, or was taken off it.
    fn place_newest(&self, compositor: &mut Compositor) {
        let newest = {
            let history = self.history.borrow();
            let Some(copy) = history.copies().next() else {
                return;
            };
            if copy.from.is_none() || self.placed.get() == Some(copy.id) {
                return;
            }
            (copy.id, copy.key())
        };
        if self.offer(compositor, &newest.1) {
            self.placed.set(Some(newest.0));
        }
    }

    /// The text on the clipboard now, as the history last read it.
    pub(crate) fn text(&self) -> Option<String> {
        use tilo_process_services::clipboard::{ClipboardBackend as _, ClipboardTarget};
        self.shell.text(ClipboardTarget::Clipboard)
    }

    /// Whether what is on the clipboard now is marked secret, as the history last looked: its text
    /// is never read, so [`Self::text`] says nothing of it.
    pub(crate) fn holds_secret(&self) -> bool {
        self.secret.get()
    }

    /// Keep the copy of a read that finished.
    fn finish_reading(&self) {
        // The read is taken out while it is looked at: the history is saved below, and a borrow
        // held across that would be a second one.
        let finished = {
            let Some(mut reading) = self.reading.take() else {
                return;
            };
            match reading.pull.drain() {
                Pulled::Pending => {
                    *self.reading.borrow_mut() = Some(reading);
                    return;
                }
                Pulled::Ready(bytes) => Some((
                    reading.change,
                    std::mem::take(&mut reading.mimes),
                    reading.pull.mime().to_owned(),
                    bytes,
                )),
                Pulled::Lost => {
                    self.seen.set(reading.change);
                    self.shell.read(reading.change, None);
                    self.files.take();
                    None
                }
            }
        };
        let Some((change, mimes, mime, bytes)) = finished else {
            return;
        };
        self.seen.set(change);
        self.shell.read(change, text_of(&mime, &bytes));
        let now = tilo_process_services::time::unix_now_ms();
        let files = tilo_ui_base::dnd::is_file_mime(&mime)
            .then(|| tilo_ui_base::dnd::copied_files(&mime, &String::from_utf8_lossy(&bytes)))
            .filter(|files| !files.paths.is_empty());
        // What is not kept is still on the clipboard, as the app in front offered it: only the
        // history the person can paste from again is off.
        let kept = ENABLED.get() && self.history.borrow_mut().record(&mimes, &mime, bytes, now);
        *self.files.borrow_mut() = files;
        if kept {
            self.save();
        }
    }

    /// The copies the history keeps, newest first, as its reading lists them: what the person can
    /// paste again, without their bytes.
    #[must_use]
    pub(crate) fn copies(&self) -> Vec<ClipboardCopy> {
        self.history
            .borrow()
            .copies()
            .map(|copy| ClipboardCopy {
                key: copy.key(),
                mime: copy.mime.clone(),
                // A copy of files is named by its first file, so the row says what was copied
                // rather than only that it was files.
                text: copy.text().map(str::to_owned).or_else(|| first_name(copy)),
                created_ms: copy.created_ms,
                pinned: copy.pinned,
                from: copy.from.clone(),
            })
            .collect()
    }

    /// Which of the history's changes a reader has already read: moves whenever what the history
    /// keeps does.
    #[must_use]
    pub(crate) const fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// Pin or unpin the copy `key` names. Returns whether the history changed.
    pub(crate) fn pin(&self, key: &str, pinned: bool) -> bool {
        let changed =
            Copy::id_of_key(key).is_some_and(|id| self.history.borrow_mut().pin(id, pinned));
        if changed {
            self.save();
        }
        changed
    }

    /// Remove the copy `key` names.
    pub(crate) fn remove(&self, key: &str) -> bool {
        let changed = Copy::id_of_key(key).is_some_and(|id| self.history.borrow_mut().remove(id));
        if changed {
            self.save();
        }
        changed
    }

    /// Whether the device keeps what the person copies, to paste again later.
    #[must_use]
    pub(crate) fn keeping() -> bool {
        ENABLED.get()
    }

    /// Keep what the person copies from now on, or stop; the copies already kept stay until the
    /// person forgets them, so nothing they may still want to paste goes without them asking.
    pub(crate) fn keep_copies(&self, on: bool) {
        if ENABLED.get() == on {
            return;
        }
        if let Err(error) = ENABLED.set(on) {
            tracing::warn!(%error, "the clipboard's keeping setting was not saved");
            return;
        }
        if on {
            // What was kept before it was turned off is here to paste again.
            self.history
                .borrow_mut()
                .restore(HISTORY.get().kept().into_iter().filter_map(copy_of));
        }
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    /// Clear the history, keeping what the person pinned. How many copies went.
    pub(crate) fn clear(&self) -> usize {
        let cleared = self.history.borrow_mut().clear();
        if cleared > 0 {
            self.save();
        }
        cleared
    }

    /// Paste the copied files into `destination` on a thread of its own, as `conflict` says when a
    /// name is taken: the staging, the syncing and the receipt are [`clipboard_files`]', and the
    /// loop only asks whether it is over ([`Self::step_files`]).
    pub(crate) fn paste_files(&self, destination: &Path, conflict: paste::Conflict) {
        if self.paste.borrow().is_some() {
            tracing::debug!("a paste of files is still going on");
            return;
        }
        let Some(files) = self.files.borrow().clone() else {
            tracing::debug!("the clipboard holds no files to paste");
            return;
        };
        let paste = paste::Paste::start(
            &files,
            destination,
            conflict,
            tilo_process_services::time::unix_now_ms(),
            &self.wake,
        );
        if let Some(paste) = paste {
            *self.paste.borrow_mut() = Some(paste);
        }
    }

    /// What the paste that just ended has to tell the person, if anything.
    pub(crate) fn step_files(&self) -> Vec<crate::platform::notice::Notice> {
        let mut paste = self.paste.borrow_mut();
        if !paste.as_ref().is_some_and(paste::Paste::finished) {
            return Vec::new();
        }
        let Some(mut done) = paste.take() else {
            return Vec::new();
        };
        drop(paste);
        crate::notices::paste_notice(&done.outcome())
            .into_iter()
            .collect()
    }

    /// This session's link to its device daemon for the clipboard: from now on what is copied
    /// here is shared through it, and the copies the person's other devices offer are read from
    /// it.
    pub(crate) fn attach_daemon(
        &self,
        daemon: &tilo_session_client::daemon_documents::DaemonShell,
        person: [u8; 32],
    ) {
        *self.remote.borrow_mut() = Some(Remote::attach(daemon, person, Arc::clone(&self.wake)));
    }

    /// Share what was copied here with the person's other devices, and take what they copied
    /// there, through the device's daemon. Returns whether the history changed. What another
    /// device shared joins the history marked with the device it came from, and is never offered
    /// back: a copy belongs to the device it was made on.
    pub(crate) fn sync_continuity(&self) -> bool {
        let remote = self.remote.borrow();
        let Some(remote) = remote.as_ref() else {
            return false;
        };
        let now = Instant::now();
        let due = self
            .synced_at
            .get()
            .is_none_or(|at| now.duration_since(at) >= SYNC_EVERY);
        if !due && !self.unshared.load(Ordering::Relaxed) {
            return false;
        }
        self.synced_at.set(Some(now));
        let changed = self.import_offered(&remote.reading().copies);
        if self.unshared.swap(false, Ordering::Relaxed) {
            let entries = self.shareable();
            if !entries.is_empty() {
                remote.share(entries, Arc::clone(&self.unshared), Arc::clone(&self.wake));
            }
        }
        changed
    }

    /// Take `copies`, what the person's other devices offer, into the history: newest first, each
    /// saying the device it came from. Returns whether the history changed.
    fn import_offered(&self, copies: &[RemoteCopy]) -> bool {
        let mut changed = false;
        {
            let partners = self.partners.borrow();
            let mut history = self.history.borrow_mut();
            // Newest first, so the front of the history is what was copied last there too.
            for entry in copies.iter().rev() {
                let Ok(bytes) = hex::decode(&entry.bytes) else {
                    continue;
                };
                let mut copy = Copy::new(&entry.mime, bytes, entry.created_unix_ms);
                copy.pinned = entry.pinned;
                copy.from = Some(entry.origin.clone());
                let partner = partners.contains(&entry.origin);
                let imported = history.import(copy);
                changed |= imported;
                if imported && partner {
                    self.place.set(true);
                }
            }
        }
        if changed {
            self.save();
        }
        if self.place.get() {
            (self.wake)();
        }
        changed
    }

    /// What was copied here, as copies the daemon carries: a copy that came from another device is
    /// theirs, and a list of files names paths that only mean something on this device.
    fn shareable(&self) -> Vec<remote::Shared> {
        let mut entries = Vec::new();
        for copy in self.history.borrow().copies() {
            if copy.from.is_some() {
                continue;
            }
            match copy.mime.as_str() {
                TEXT_MIME => {
                    if copy.text().is_none() {
                        continue;
                    }
                }
                mime if SHARED_MIMES.contains(&mime) => {}
                _ => continue,
            }
            entries.push(remote::Shared {
                mime: copy.mime.clone(),
                bytes: copy.bytes.clone(),
                created_unix_ms: copy.created_ms,
                pinned: copy.pinned,
            });
        }
        entries
    }

    /// Queue what quick settings asked for, for the loop that has the compositor.
    pub(crate) fn ask(&self, ask: Ask) {
        self.asks.borrow_mut().push(ask);
    }

    /// Whether a copy is to be pasted on the next [`Self::serve_asks`].
    pub(crate) fn pasting(&self) -> bool {
        self.asks
            .borrow()
            .iter()
            .any(|ask| matches!(ask, Ask::Paste(_)))
    }

    /// Carry out what quick settings asked: put a copy back on the clipboard and paste it into the
    /// app in front, or put what a surface hands the person on it.
    pub(crate) fn serve_asks(&self, compositor: &mut Compositor) {
        // What the session's own surfaces copied is the person's copy, as an app's is.
        for text in self.shell.take_copies() {
            self.copy_text(compositor, text);
        }
        for ask in std::mem::take(&mut *self.asks.borrow_mut()) {
            match ask {
                Ask::Paste(key) => {
                    self.paste(compositor, &key);
                }
                Ask::Copy { text, kept_for } => match kept_for {
                    // A credential the session hands over: on the clipboard for as long as it is
                    // wanted there, and never kept among the person's copies.
                    Some(kept_for) => {
                        self.copy_for_person(
                            compositor,
                            tilo_compositor::clipboard_history::TEXT_MIME,
                            text.into_bytes(),
                            Some(kept_for),
                        );
                    }
                    // What the person asked to copy: the history takes it in as it takes what
                    // they copied in an app.
                    None => {
                        self.copy_text(compositor, text);
                    }
                },
            }
        }
    }

    /// Put the copy `key` names on the clipboard and have the app in front paste it. False when
    /// there is no such copy.
    pub(crate) fn paste(&self, compositor: &mut Compositor, key: &str) -> bool {
        if !self.offer(compositor, key) {
            return false;
        }
        Self::paste_into_focus(compositor);
        true
    }

    /// Put the copy `key` names on the clipboard, as the session's own offer rather than a new copy
    /// of the person's. False when there is no such copy, or the clipboard did not take it.
    fn offer(&self, compositor: &mut Compositor, key: &str) -> bool {
        let offer = {
            let history = self.history.borrow();
            let Some(copy) = history.find(key) else {
                return false;
            };
            (copy.mime.clone(), copy.bytes.clone())
        };
        let text = text_of(&offer.0, &offer.1);
        if let Err(error) = compositor.set_selection(Selection::Clipboard, vec![offer]) {
            tracing::warn!(%error, "the copy could not be put on the clipboard");
            return false;
        }
        // The session's own offer is not a copy the person made.
        self.seen
            .set(compositor.selection_changes(Selection::Clipboard));
        self.shell.read(self.seen.get(), text);
        true
    }

    /// Offer `mime` and `bytes` on the clipboard for the person to paste somewhere else, without
    /// keeping them: a dictated transcript lives in the dictation's private draft until they
    /// discard it, not in the clipboard's history, and an invitation's link is a credential.
    /// `kept_for` is how long a credential stays there before the session takes it back, when
    /// nothing of the person's has copied since. False when the clipboard did not take it.
    pub(crate) fn copy_for_person(
        &self,
        compositor: &mut Compositor,
        mime: &str,
        bytes: Vec<u8>,
        kept_for: Option<Duration>,
    ) -> bool {
        let text = text_of(mime, &bytes);
        if let Err(error) =
            compositor.set_selection(Selection::Clipboard, vec![(mime.to_owned(), bytes)])
        {
            tracing::warn!(%error, "the transcript could not be put on the clipboard");
            return false;
        }
        // The session's own offer is not a copy the person made.
        self.seen
            .set(compositor.selection_changes(Selection::Clipboard));
        self.shell.read(self.seen.get(), text);
        self.kept_until
            .set(kept_for.and_then(|kept| Instant::now().checked_add(kept)));
        true
    }

    /// Put `text` on the clipboard as a copy of the person's own: what they asked to copy, here or
    /// in an app of theirs, so the history keeps it as it keeps what they copied.
    fn copy_text(&self, compositor: &mut Compositor, text: String) -> bool {
        self.copy_offer(
            compositor,
            Selection::Clipboard,
            vec![(
                tilo_compositor::clipboard_history::TEXT_MIME.to_owned(),
                text.into_bytes(),
            )],
        )
    }

    /// Put `offer` — one copy's formats and their bytes — on `selection` as a copy of the
    /// person's own: what an app's `clipboard.copy` offers, and what an image pasted anywhere
    /// offers, so the history keeps it as it keeps what the person copied in an app.
    pub(crate) fn copy_offer(
        &self,
        compositor: &mut Compositor,
        selection: Selection,
        offer: Vec<(String, Vec<u8>)>,
    ) -> bool {
        if let Err(error) = compositor.set_selection(selection, offer) {
            tracing::warn!(%error, "the copy could not be put on the clipboard");
            return false;
        }
        // The history reads a Ctrl+C copy back on its next pass, as it reads one of any app's;
        // the primary selection is not a copy of the person's, and the history does not keep it.
        if selection == Selection::Clipboard {
            self.kept_until.set(None);
        }
        true
    }

    /// Take back what the session put on the clipboard, once the time it was put there for is up
    /// and it is still what is there: a copy of the person's own made since keeps its place.
    fn take_back_when_due(&self, compositor: &mut Compositor) {
        let Some(due) = self.kept_until.get() else {
            return;
        };
        if Instant::now() < due {
            return;
        }
        self.kept_until.set(None);
        if compositor.selection_changes(Selection::Clipboard) != self.seen.get() {
            return;
        }
        if let Err(error) = compositor.set_selection(Selection::Clipboard, Vec::new()) {
            tracing::warn!(%error, "the link could not be taken off the clipboard");
            return;
        }
        self.seen
            .set(compositor.selection_changes(Selection::Clipboard));
    }

    /// Make the field that holds the keyboard paste: the app in front with the chord it pastes
    /// with, or a field of the session's own (the shell's search) with Ctrl+V.
    fn paste_into_focus(compositor: &mut Compositor) {
        let window = if compositor.surface_takes_keys() {
            None
        } else {
            compositor.focused_window()
        };
        let ids: Vec<&str> = window
            .as_ref()
            .and_then(|window| window.app_id.as_deref())
            .into_iter()
            .collect();
        let section = settings_store::load_section(paste_shortcut::SECTION);
        let overrides = paste_shortcut::overrides_from_section(&section);
        let chord = if ids.is_empty() {
            PasteShortcut::CtrlV
        } else {
            paste_shortcut::resolve_ids(&ids, &overrides)
        };
        let (ctrl, shift) = match chord {
            PasteShortcut::CtrlV => (true, false),
            PasteShortcut::CtrlShiftV => (true, true),
        };
        let press = |compositor: &mut Compositor, keycode: u32, pressed: bool| {
            if let Err(error) = compositor.input(InputEvent::Key { keycode, pressed }) {
                tracing::warn!(%error, keycode, pressed, "the paste chord was not sent");
            }
        };
        if ctrl {
            press(compositor, KEY_LEFTCTRL, true);
        }
        if shift {
            press(compositor, KEY_LEFTSHIFT, true);
        }
        press(compositor, KEY_V, true);
        press(compositor, KEY_V, false);
        if shift {
            press(compositor, KEY_LEFTSHIFT, false);
        }
        if ctrl {
            press(compositor, KEY_LEFTCTRL, false);
        }
    }

    /// Write the history through this device's settings document.
    fn save(&self) {
        let stored = StoredHistory {
            copies: self
                .history
                .borrow()
                .copies()
                .map(|copy| {
                    StoredCopy::of(
                        &copy.mime,
                        &copy.bytes,
                        copy.created_ms,
                        copy.pinned,
                        copy.from.as_deref(),
                    )
                })
                .collect(),
        };
        self.unshared.store(true, Ordering::Relaxed);
        self.generation.set(self.generation.get().wrapping_add(1));
        if let Err(error) = HISTORY.set(stored) {
            tracing::warn!(%error, "the clipboard history was not saved");
        }
    }
}

/// The clipboard as the session's services publish it: what the person can paste again, which only
/// a granted caller reads, and the action pasting copied files into a folder.
pub(crate) struct Served {
    clipboard: Rc<Clipboard>,
    /// The history's generation last reported as what its reading shows.
    reported: Cell<u64>,
}

impl Served {
    /// The service publishing `clipboard` .
    pub(crate) fn new(clipboard: Rc<Clipboard>) -> Self {
        Self {
            reported: Cell::new(clipboard.generation()),
            clipboard,
        }
    }
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![clipboard_resource()]
    }

    /// The copies, newest first: personal, so only a grant the workspace gives reads them.
    fn read(&self, resource: &str) -> Option<Value> {
        (resource == CLIPBOARD_RESOURCE).then(|| {
            reading(&ClipboardView {
                copies: self.clipboard.copies(),
                keeping: Clipboard::keeping(),
            })
        })
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        match decode::<ClipboardAction>(&self.resources(), resource, action, arguments)? {
            ClipboardAction::Paste { copy } => self.clipboard.ask(Ask::Paste(copy)),
            ClipboardAction::Pin { copy, pinned } => {
                self.clipboard.pin(&copy, pinned);
            }
            ClipboardAction::Remove { copy } => {
                self.clipboard.remove(&copy);
            }
            ClipboardAction::Clear => {
                self.clipboard.clear();
            }
            ClipboardAction::KeepCopies { on } => self.clipboard.keep_copies(on),
            ClipboardAction::Copy { text } => self.clipboard.ask(Ask::Copy {
                text,
                kept_for: None,
            }),
            ClipboardAction::PasteFiles {
                destination,
                conflict,
            } => {
                let Some(chosen) = paste::Conflict::parse(conflict.as_deref()) else {
                    return Err(ApiError::InvalidArguments(format!(
                        "{:?} is not a paste conflict policy: keep-both, skip or replace",
                        conflict.as_deref().unwrap_or_default()
                    )));
                };
                self.clipboard.paste_files(Path::new(&destination), chosen);
            }
        }
        Ok(Started::Done(ActionOutput::default()))
    }

    fn poll(&mut self) -> bool {
        let generation = self.clipboard.generation();
        if self.reported.get() == generation {
            return false;
        }
        self.reported.set(generation);
        true
    }
}

pub(crate) use tilo_device_surfaces::clipboard::{ClipboardAction, ClipboardView};

/// What the person copied, and pasting it into a folder.
fn clipboard_resource() -> ResourceSpec {
    offer::<ClipboardAction>(
        tilo_resource::LiveRow::typed::<ClipboardRoot>(CLIPBOARD_RESOURCE, t("session-clipboard"))
            .into_resource()
            .with_personal_reading(),
    )
}

/// The clipboard as the session publishes it: what was copied here, and what a paste does. Its
/// kind is what an app's signed manifest declares to read it: what a person copied is theirs,
/// and Settings, which offers their paste shortcuts, names the kind.
#[derive(tilo_resource::Row)]
#[row(
    kind = "so.tilo.session.clipboard",
    label = "Clipboard",
    effects = ClipboardAction
)]
pub(crate) struct ClipboardRoot;

/// How often the copies the person's other devices offer are read when nothing was copied here.
const SYNC_EVERY: Duration = Duration::from_millis(500);

/// The formats that mean the same thing on every device: pictures and formatted text. A file list
/// is a copy of paths, which a paste on another device could not open.
const SHARED_MIMES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "text/html"];

/// The first file a copy of files names.
fn first_name(copy: &Copy) -> Option<String> {
    if !tilo_ui_base::dnd::is_file_mime(&copy.mime) {
        return None;
    }
    let files = tilo_ui_base::dnd::copied_files(&copy.mime, copy.utf8()?);
    let name = files.paths.first()?.file_name()?;
    Some(name.to_string_lossy().into_owned())
}

/// The copy a stored one holds; `None` for one whose payload did not survive.
fn copy_of(stored: StoredCopy) -> Option<Copy> {
    let bytes = stored.payload();
    if bytes.is_empty() {
        return None;
    }
    let mut copy = Copy::new(&stored.mime, bytes, stored.created_ms);
    copy.pinned = stored.pinned;
    copy.from = stored.from;
    Some(copy)
}

/// The text a copy of `mime` 's `bytes` pastes as, when it is text.
fn text_of(mime: &str, bytes: &[u8]) -> Option<String> {
    (mime == TEXT_MIME).then(|| String::from_utf8_lossy(bytes).into_owned())
}

/// evdev codes of the paste chord.
const KEY_LEFTCTRL: u32 = 29;
const KEY_LEFTSHIFT: u32 = 42;
const KEY_V: u32 = 47;

/// Offer the files `files` names on the desktop's clipboard, as a file manager does: the copy a
/// person pastes into any app, and which the clipboard's next read takes in as their own copy.
pub(crate) fn offer_files(compositor: &mut Compositor, files: &CopiedFiles) {
    let offer = vec![
        (
            tilo_ui_base::dnd::COPIED_FILES_MIME.to_owned(),
            tilo_ui_base::dnd::copied_files_list(&files.paths, files.cut).into_bytes(),
        ),
        (
            tilo_ui_base::dnd::URI_LIST_MIME.to_owned(),
            tilo_ui_base::dnd::uri_list(&files.paths).into_bytes(),
        ),
    ];
    if let Err(error) = compositor.set_selection(Selection::Clipboard, offer) {
        tracing::warn!(%error, "the copied files could not be put on the clipboard");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy another of the person's devices made.
    fn offered(origin: &str, text: &str, created_unix_ms: u64) -> RemoteCopy {
        RemoteCopy {
            origin: origin.to_owned(),
            mime: TEXT_MIME.to_owned(),
            bytes: hex::encode(text.as_bytes()),
            created_unix_ms,
            pinned: false,
        }
    }

    /// What the person copied on another device joins the history newest first, saying which
    /// device it came from, and is never offered back: a copy belongs to the device it was made
    /// on.
    #[test]
    fn a_copy_from_another_device_joins_the_history_and_is_never_shared_back() {
        let _home = tilo_test_env::TestHome::new().expect("a home");
        let clipboard = Clipboard::new(Arc::new(|| {}));
        let copies = vec![
            offered("laptop", "made there", 20),
            offered("desk", "made before", 10),
        ];
        assert!(
            clipboard.import_offered(&copies),
            "the copies are new to the history"
        );
        let listed: Vec<(Option<String>, Option<String>)> = clipboard
            .history
            .borrow()
            .copies()
            .map(|copy| (copy.text().map(str::to_owned), copy.from.clone()))
            .collect();
        assert_eq!(
            listed,
            vec![
                (Some("made there".to_owned()), Some("laptop".to_owned())),
                (Some("made before".to_owned()), Some("desk".to_owned())),
            ],
            "newest first, each saying the device it came from"
        );
        assert!(
            !clipboard.import_offered(&copies),
            "the same copies are not taken twice"
        );
        assert!(
            clipboard.shareable().is_empty(),
            "a copy from another device is never offered back"
        );
    }
}
