//! What the home-screen card shows of what waits for the person.
//!
//! The Android widget reads the file [`WIDGET_FILE`] in the words a notification shows
//! ([`tilo_person_services::person_telling::words_outside`]), so a phone on a table shows no more
//! than its lock screen. The log's reading writes it while the app runs, and a push through
//! [`Snapshot::remember`] while it is closed.

use crate::unified_push::{Push, link_named, tag_named};

/// Where the home-screen widget reads what to show, under the phone's data, as its Android half
/// opens it.
pub const WIDGET_FILE: &str = "tilo/widget.json";
/// The most things the widget shows: a home-screen card reads as much.
const WIDGET_ITEMS: usize = 3;

/// What the home-screen widget shows of the person's log: the things that wait, newest first. It
/// holds the words a notification holds, so a phone on a table shows no more than its lock screen.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    #[serde(default)]
    pub items: Vec<Item>,
}

/// One thing the widget shows, and what a tap on it opens.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Item {
    pub title: String,
    pub body: String,
    /// The name this device knows the thing by, as its notification is named: what a push says it
    /// by, so the same thing is one row here however often it is told.
    #[serde(default)]
    pub tag: String,
    /// The link a tap opens, as a notification's: the push's name of the thing, which the phone
    /// finds in the person's log when it opens.
    #[serde(default)]
    pub link: String,
}

impl Snapshot {
    /// What a reading of the log shows, newest first: each thing that waits, under the name this
    /// device knows it by, opening where the thing says.
    #[must_use]
    pub fn of(
        reading: &tilo_person_services::person_telling::reading::Reader,
        tag: impl Fn(&str) -> String,
    ) -> Self {
        Self {
            items: reading
                .waiting()
                .into_iter()
                .take(WIDGET_ITEMS)
                .map(|told| {
                    let tag = tag(&told.id);
                    let (title, body) = tilo_person_services::person_telling::words_outside(told);
                    Item {
                        title,
                        body,
                        link: link_named(&tag),
                        tag,
                    }
                })
                .collect(),
        }
    }

    /// What a push says the widget shows: the thing it names stands first, or is taken away where
    /// it waits no more, under the name its notification stands under.
    pub fn pushed(&mut self, push: &Push) {
        let tag = tag_named(&push.tag);
        self.items.retain(|item| item.tag != tag);
        if !push.gone {
            self.items.insert(
                0,
                Item {
                    title: push.title.clone(),
                    body: push.body.clone(),
                    // A tap on the row opens the thing: the link names it as the notification
                    // does, and the phone reads the person's log for where it is.
                    link: link_named(&tag),
                    tag,
                },
            );
            self.items.truncate(WIDGET_ITEMS);
        }
    }

    /// Take what a push says into the snapshot kept at `path`: the one tell the phone receives,
    /// whether its app runs or not.
    ///
    /// # Errors
    /// The snapshot at `path` is not written.
    pub fn remember(path: &std::path::Path, push: &Push) -> Result<(), String> {
        let mut snapshot = Self::read(path);
        snapshot.pushed(push);
        snapshot.write(path)
    }

    /// The snapshot kept at `path`, or nothing where none is.
    #[must_use]
    pub fn read(path: &std::path::Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Keep `self` at `path`.
    ///
    /// # Errors
    /// The snapshot does not encode, or the file is not written.
    pub fn write(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        }
        let text = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        std::fs::write(path, text).map_err(|error| error.to_string())
    }
}
