//! The clipboard's history: recording what is copied, publishing it to the
//! person's device panel, and pasting a chosen copy back into the app in
//! front.
//!
//! A copy is kept as one format's bytes, content-addressed, as a record of
//! its own in the person's workspace ([`records`]): it survives the session,
//! what the person pinned is still there tomorrow, and a copy made on one of
//! their devices is there on the next as any record of theirs is. A copy its
//! source marks secret is never kept, so it never leaves the device.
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
use std::time::{Duration, Instant};

use std::path::Path;

use serde_json::{Map, Value};
use settings_store::clipboard_history::ENABLED;
use settings_store::paste_shortcut::{self, PasteShortcut};
use tilo_actions::{ActionOutput, ApiError, ResourceSpec};
use tilo_compositor::clipboard_history::{
    Copy, History, Pull, Pulled, TEXT_MIME, is_secret, kept_mime,
};
use tilo_compositor::{Compositor, InputEvent, Selection};

use crate::hosted::ClipboardCopy;
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_ui_base::dnd::CopiedFiles;

mod on_device;
pub(crate) mod paste;
mod records;
mod surface;
use crate::controls::CLIPBOARD_RESOURCE;
use crate::i18n::t;
use records::Records;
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
    /// The history's records in the person's workspace, once the session reaches it: what keeps
    /// each copy, and what brings the copies made on their other devices.
    records: RefCell<Option<Records>>,
    /// Where this device keeps the history while it does not leave it, so that it outlasts the
    /// session: continuity is off, or no workspace of the person's keeps it.
    on_device: RefCell<Option<on_device::OnDevice>>,
    /// What keeping the history on this device failed with, until the person is told.
    not_kept: RefCell<Vec<String>>,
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
    /// The history, empty until the person's records are read ([`Self::attach_daemon`]).
    pub(crate) fn new(wake: tilo_service::Wake) -> Self {
        Self {
            history: RefCell::new(History::default()),
            reading: RefCell::new(None),
            seen: Cell::new(0),
            secret: Cell::new(false),
            kept_until: Cell::new(None),
            asks: RefCell::new(Vec::new()),
            generation: Cell::new(0),
            files: RefCell::new(None),
            // A paste the last session was in the middle of is undone here.
            paste: RefCell::new(paste::Paste::unfinished(&wake)),
            records: RefCell::default(),
            on_device: RefCell::default(),
            not_kept: RefCell::default(),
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
                    // A copy larger than the pipe holds arrives over several passes: ask for the
                    // next one rather than wait for something else to move.
                    (self.wake)();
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
        self.take_copy(&mimes, &mime, bytes);
    }

    /// Take what the selection offered, `mimes`, read as `mime`'s `bytes`: the files a paste into
    /// a folder takes, and the history's copy unless the source marked it secret.
    fn take_copy(&self, mimes: &[String], mime: &str, bytes: Vec<u8>) {
        let now = tilo_process_services::time::unix_now_ms();
        let files = tilo_ui_base::dnd::is_file_mime(mime)
            .then(|| tilo_ui_base::dnd::copied_files(mime, &String::from_utf8_lossy(&bytes)))
            .filter(|files| !files.paths.is_empty());
        // What is not kept is still on the clipboard, as the app in front offered it: only the
        // history the person can paste from again is off. A secret is refused by the history.
        let kept = ENABLED.get() && self.history.borrow_mut().record(mimes, mime, bytes, now);
        *self.files.borrow_mut() = files;
        if kept {
            // A copy the person keeps from their other devices stays on this one alone.
            if continuing()
                && let (Some(records), Some(copy)) = (
                    self.records.borrow().as_ref(),
                    self.history.borrow().copies().next(),
                )
            {
                records.keep(copy.clone());
            }
            self.moved();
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
            if let Some(records) = self.records.borrow().as_ref() {
                records.pin(key, pinned);
            }
            self.moved();
        }
        changed
    }

    /// Remove the copy `key` names.
    pub(crate) fn remove(&self, key: &str) -> bool {
        let changed = Copy::id_of_key(key).is_some_and(|id| self.history.borrow_mut().remove(id));
        if changed {
            if let Some(records) = self.records.borrow().as_ref() {
                records.forget(key);
            }
            self.moved();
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
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    /// Clear the history, keeping what the person pinned. How many copies went.
    pub(crate) fn clear(&self) -> usize {
        let unpinned: Vec<String> = self
            .history
            .borrow()
            .copies()
            .filter(|copy| !copy.pinned)
            .map(Copy::key)
            .collect();
        let cleared = self.history.borrow_mut().clear();
        if cleared > 0 {
            if let Some(records) = self.records.borrow().as_ref() {
                for key in &unpinned {
                    records.forget(key);
                }
            }
            self.moved();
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

    /// What the paste that just ended has to tell the person, and each copy the person's
    /// workspace refused to keep, if anything.
    pub(crate) fn step_files(&self) -> Vec<crate::platform::notice::Notice> {
        let mut notices: Vec<crate::platform::notice::Notice> = self
            .records
            .borrow()
            .as_ref()
            .map(Records::take_refused)
            .unwrap_or_default()
            .into_iter()
            .chain(self.not_kept.borrow_mut().drain(..))
            .map(|reason| crate::notices::clipboard_refused_notice(&reason))
            .collect();
        let mut paste = self.paste.borrow_mut();
        if !paste.as_ref().is_some_and(paste::Paste::finished) {
            return notices;
        }
        let Some(mut done) = paste.take() else {
            return notices;
        };
        drop(paste);
        notices.extend(crate::notices::paste_notice(&done.outcome()));
        notices
    }

    /// Keep the history as records of the person's workspace, which the device's daemon holds:
    /// from now on what is copied here is a record of its own, and the copies made on the
    /// person's other devices come with theirs. `device` is this device.
    pub(crate) fn attach_daemon(
        &self,
        daemon: &tilo_session_client::daemon_documents::DaemonShell,
        content: &Arc<crate::record_content::RecordContent>,
        person: [u8; 32],
        device: [u8; 32],
    ) {
        let store = Arc::new(records::DaemonStore::new(daemon, &person, content));
        self.attach_records(store, &person, &device);
    }

    /// Keep the history as records of `store`.
    fn attach_records(&self, store: Arc<dyn records::Store>, person: &[u8; 32], device: &[u8; 32]) {
        let records = Records::start(
            store,
            hex::encode(device),
            hex::encode(person),
            Arc::clone(&self.wake),
        );
        // What was copied before the workspace was reached is kept now.
        if continuing() {
            for copy in self
                .history
                .borrow()
                .copies()
                .filter(|copy| copy.from.is_none())
            {
                records.keep(copy.clone());
            }
        }
        *self.records.borrow_mut() = Some(records);
    }

    /// Take the copies the person's records hold, made here and on their other devices, into
    /// the history. Returns whether the history changed. A copy of files another device made
    /// names paths there, and is left out here.
    pub(crate) fn sync_continuity(&self) -> bool {
        // With clipboard continuity off, this device's history is its own: it neither takes the
        // records nor writes them, and keeps what was copied here for this session.
        if !continuing() {
            return false;
        }
        let taken = self.records.borrow().as_ref().and_then(Records::take);
        let Some(copies) = taken else {
            return false;
        };
        let copies: Vec<Copy> = copies
            .into_iter()
            .filter(|copy| copy.from.is_none() || !tilo_ui_base::dnd::is_file_mime(&copy.mime))
            .collect();
        let before: BTreeSet<[u8; 32]> =
            self.history.borrow().copies().map(|copy| copy.id).collect();
        if self.history.borrow().copies().eq(copies.iter()) {
            return false;
        }
        // What the devices sharing the person's keyboard and pointer copy goes on the clipboard
        // here as it arrives.
        if let Some(newest) = copies.first()
            && !before.contains(&newest.id)
            && newest
                .from
                .as_ref()
                .is_some_and(|from| self.partners.borrow().contains(from))
        {
            self.place.set(true);
            (self.wake)();
        }
        self.history.borrow_mut().restore(copies);
        self.generation.set(self.generation.get().wrapping_add(1));
        true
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

    /// Tell the history's readers it moved, and keep it on this device while it stays here.
    fn moved(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        if self.leaves_device() {
            return;
        }
        if let Some(on_device) = self.on_device.borrow().as_ref()
            && let Err(error) = on_device.write(self.history.borrow().copies())
        {
            tracing::warn!(%error, "the clipboard history was not kept on this device");
            self.not_kept.borrow_mut().push(error);
        }
    }

    /// Keep the history in `state`, the session's own state directory, while it does not leave
    /// this device, and take back what was kept there.
    pub(crate) fn keep_on_device(&self, state: &std::path::Path) {
        let on_device = on_device::OnDevice::under(state);
        if !self.leaves_device() && self.history.borrow().copies().next().is_none() {
            match on_device.read() {
                Ok(copies) => self.history.borrow_mut().restore(copies),
                Err(error) => {
                    tracing::warn!(%error, "the clipboard history kept on this device was lost");
                    self.not_kept.borrow_mut().push(error);
                }
            }
            self.generation.set(self.generation.get().wrapping_add(1));
        }
        *self.on_device.borrow_mut() = Some(on_device);
    }

    /// Whether the history is the person's records, which keep it and carry it to their other
    /// devices: continuity is on and the session reaches their workspace.
    fn leaves_device(&self) -> bool {
        continuing() && self.records.borrow().is_some()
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

/// The first file a copy of files names.
fn first_name(copy: &Copy) -> Option<String> {
    if !tilo_ui_base::dnd::is_file_mime(&copy.mime) {
        return None;
    }
    let files = tilo_ui_base::dnd::copied_files(&copy.mime, copy.utf8()?);
    let name = files.paths.first()?.file_name()?;
    Some(name.to_string_lossy().into_owned())
}

/// Whether the person lets what they copy continue on their other devices: clipboard continuity
/// under the master switch, each on unless they turned it off.
fn continuing() -> bool {
    settings_store::continuity_privacy::ContinuityCapability::Clipboard.allowed()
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
#[path = "tests.rs"]
mod tests;
