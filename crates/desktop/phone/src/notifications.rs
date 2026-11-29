//! What the person was told, as the phone's notifications show it while the app runs.
//!
//! The person's log is read once, in [`Reader`], which the session's notification centre keeps
//! too: this reads the log as one of the person's devices asks it, shows what the reading says
//! moved, answers a thing on another device's answer, and withdraws it where the log says it waits
//! no more. Its buttons are notification actions, and each opens the phone at what the thing is
//! about.
//!
//! Each notification is named under what this device's push key makes
//! ([`person_telling::known_as`]) — the name the host's push to a closed app shows it under, so a
//! push and the log's own reading are one notification, not two. The widget is written from the
//! same reading ([`crate::widget`]), so it shows what the notifications show.

use tilo_person_services::person_telling::reading::Reader;
use tilo_person_services::person_telling::{self, About, Told};
use tilo_process_services::notify::{Notification, Notifier};

use crate::unified_push::{Tap, link_named, tag_named};
use crate::widget::{Snapshot, WIDGET_FILE};

/// The reading of the person's log, and this device's push auth secret where it handed one over.
#[derive(Default)]
pub struct Notices {
    reader: Reader,
    auth: Option<Vec<u8>>,
}

impl Notices {
    /// The reading of a device whose push auth secret is `auth`, where it handed an address over.
    #[must_use]
    pub fn new(auth: Option<Vec<u8>>) -> Self {
        Self {
            auth,
            ..Self::default()
        }
    }

    /// This device's push auth secret, as the names the host's pushes use.
    pub fn holding(&mut self, auth: Vec<u8>) {
        self.auth = Some(auth);
    }

    /// Read what the person was told in `workspace` and show, raise or withdraw what changed since
    /// the last look.
    ///
    /// # Errors
    /// The daemon did not answer what the person was told.
    pub fn catch_up(
        &mut self,
        device: &tilo_runtime::in_process::PersonActions,
        workspace: &str,
        notifier: &dyn Notifier,
    ) -> Result<(), String> {
        let list = device
            .told(workspace, self.reader.after(), 0, "Phone")
            .map_err(|error| format!("{error:#}"))?;
        let changes = self.reader.take(list);
        if changes.stood.is_empty() && changes.went.is_empty() {
            return Ok(());
        }
        for (told, again) in &changes.stood {
            self.show(told, *again || !told.pushed.is_empty(), notifier);
        }
        for id in &changes.went {
            let _ = notifier.withdraw(&self.tag_of(id));
        }
        // The widget is drawn as the notices go: it reads what is written before.
        self.published();
        Ok(())
    }

    /// Show `told` where it waits for the person, silently where it replaces what the phone
    /// already showed; a notice that could not be shown is shown again at the next look.
    fn show(&mut self, told: &Told, again: bool, notifier: &dyn Notifier) {
        let tag = self.tag_of(&told.id);
        let link = link_named(&tag);
        let (title, body) = person_telling::words_outside(told);
        let mut notice = Notification::new(tag, title, body).with_activation(link.clone());
        for action in told
            .actions
            .iter()
            .take(tilo_process_services::notify::MAX_BUTTONS)
        {
            notice = notice.with_button(
                action.label.clone(),
                format!("{link}/{}", hex::encode(action.id.as_bytes())),
            );
        }
        if again {
            notice = notice.quietly();
        }
        if notifier.show(&notice).is_err() {
            self.reader.forget(&told.id);
        }
    }

    /// The name this device knows the thing `id` by: its push name where it handed an address
    /// over, and its own id where it did not (nothing is pushed to it then, so nothing can have
    /// shown it there).
    #[must_use]
    fn tag_of(&self, id: &str) -> String {
        match &self.auth {
            Some(auth) => tag_named(&person_telling::known_as(auth, id)),
            None => tag_named(id),
        }
    }

    /// What a link one of the phone's notifications opens names: none for a link this app does
    /// not open. A push names the thing as its notification does, never by its id: the log says
    /// which thing that name is.
    #[must_use]
    pub fn tapped(&self, link: &str) -> Option<Tap> {
        let tap = Tap::read(link)?;
        let told = self
            .reader
            .standing()
            .find(|told| self.tag_of(&told.id) == tap.told)
            .map_or(tap.told, |told| told.id.clone());
        Some(Tap {
            told,
            action: tap.action,
        })
    }

    /// Where the thing `id` is, as the log last said.
    #[must_use]
    pub fn about_of(&self, id: &str) -> Option<&About> {
        self.reader.about(id)
    }

    /// What the widget shows now: the things that wait, newest first.
    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        Snapshot::of(&self.reader, |id| self.tag_of(id))
    }

    /// Write what the widget shows where its reader is: the Android widget opens this file, and
    /// is asked to draw again as each notice stands or goes.
    pub fn published(&self) {
        let Some(data) = tilo_paths::data_dir() else {
            return;
        };
        if let Err(error) = self.snapshot().write(&data.join(WIDGET_FILE)) {
            tracing::debug!(%error, "what the widget shows is not written");
        }
    }
}
