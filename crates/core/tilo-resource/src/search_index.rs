//! An app's search entries as the system's persistent search index takes
//! them.
//!
//! A running app publishes what its search finds (each entry's title,
//! secondary line and short fields, keyed by the stable resource id a hit
//! opens) to the session over its certified broker route, and the session
//! keeps it after the app closes, so the app's content stays findable
//! whether or not it runs. Only short metadata crosses: prose bodies stay in
//! the app, and a secret-bearing entry ([`IndexEntry::secret`]) carries what
//! the app chose to show of it (a name, a username, a site), never a secret.
//!
//! Every text is the one the session's person reads: text derived from rich
//! text reads each reference as it reads for them (a resource they hold by
//! its title now, one they cannot read as not shared,
//! `tilo_reference::embed::read_text`), never as the run it was written
//! with, so the index never matches a query against a title they cannot
//! read.
//!
//! The publication is incremental: a [`Publisher`] remembers what its
//! connection last sent and sends an [`IndexDelta`] of what changed, the
//! whole set again (`reset`) only on a new route.
//!
//! The types live here, in the toolkit-free resource layer, because both
//! halves that publish to the one index read them: a toolkit app's window
//! (`tilo_ui`) and a tilolang app's instance, whose host links no widget.

use std::collections::{BTreeMap, HashMap};

/// Encoded bytes one [`IndexDelta`] may take; a larger change is sent as
/// several.
pub const MAX_DELTA_BYTES: usize = 512 * 1024;
/// Bytes of one text an entry carries (its title, its secondary line, one
/// field); longer text is cut at a character boundary.
pub const MAX_TEXT_BYTES: usize = 512;
/// Bytes of a resource id, action or key.
pub const MAX_ID_BYTES: usize = 1024;
/// Short fields one entry is found by.
pub const MAX_FIELDS: usize = 32;
/// Entries one publication holds; the rest of a larger set is not indexed.
pub const MAX_ENTRIES: usize = 20_000;

/// A published action a hit invokes: an action of a resource the app
/// publishes, by their ids.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct IndexAction {
    pub resource: String,
    pub action: String,
    /// The app that publishes the action, where it is not the app the entry was published from: a
    /// system record's row opens the app that shows it (Settings' `open_pane`), which is not the
    /// app that keeps the record. `None` for the publishing app's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// The arguments the action runs with, by parameter name, beyond what the index gives it (a
    /// hit's anchor). Empty for an action that takes none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub arguments: std::collections::BTreeMap<String, serde_json::Value>,
}

/// How much a match in one of an entry's fields counts.
///
/// It is what an app tells the index about its entry, and what a search hit carries back, so the
/// two read one vocabulary.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, crate::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IndexWeight {
    /// The name a person looks for.
    Title,
    /// A stable identity typed verbatim: an address, a site, a username.
    Identity,
    /// A secondary line: an author, a sender, a folder.
    Subtitle,
    /// Other short fields: labels, tags, a subject.
    Metadata,
    /// Short prose.
    Body,
}

/// What kind of thing an entry is, where the app keeps something the shell's
/// generic rows would read poorly: each is its own section, drawn as what it
/// is rather than as a record.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, crate::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IndexKind {
    /// An agent of the workspace, opened in the conversation it answers in.
    Agent,
    /// A conversation: a channel, a group or a direct message.
    Conversation,
    /// One message in a conversation, opened where it sits.
    Message,
    /// A person or an agent the workspace knows, drawn as themselves.
    Person,
    /// A device of the person's, opened in the app that lists them.
    Device,
    /// An account the workspace connected, opened where its app shows it.
    Account,
    /// A file or a folder of the workspace, opened in Files at its path.
    File,
}

/// A person or an agent an entry is about: who a row shows and what it says
/// under its name.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, crate::JsonSchema,
)]
pub struct IndexPerson {
    /// The name the record gives them, when it can say it; empty: what their
    /// `anchor` is called now.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The resource that names them when the record only holds their id
    /// (`chat.workspace/people/…`), empty when there is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub anchor: String,
    /// Their stable id: picks their colour and their picture.
    pub identity: String,
    /// Whether they are an agent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent: bool,
}

/// One search entry, as the system index keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IndexEntry {
    /// Stable within the app's publication: the resource id, or the
    /// resource and action a hit invokes.
    pub key: String,
    /// The stable resource id a hit opens: the entry's anchor, else the
    /// resource of its action. Without an action (or once it is gone) a
    /// hit opens the app here through its `open` action.
    pub resource: String,
    /// The published action a hit invokes, when the entry names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<IndexAction>,
    /// The resource this one lives in, when it is an item of one: the book a
    /// chapter is of, the notebook a note is in, the folder a file is in.
    /// What a search scoped to that resource narrows to; `None` for a
    /// resource that lives on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// The result group the app lists the entry under ("Passwords").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// What kind of thing it is, when the app keeps something the shell's
    /// generic rows would read poorly (an agent, a conversation, a message).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<IndexKind>,
    /// Who the row shows, in the order people read them: the first is its
    /// avatar, the rest its faces. The sender of a message, the people in a
    /// conversation, the agent itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<IndexPerson>,
    /// Where it is, for a message: the conversation it sits in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<IndexPerson>,
    /// When it happened, in seconds since the Unix epoch: the row says how
    /// long ago.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<i64>,
    /// A named icon (a lucide kebab name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A nudge over an equal match (a favourite), never an override.
    #[serde(default)]
    pub boost: i32,
    /// More short text the entry is found by, each with its weight.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<(String, IndexWeight)>,
    /// The entry describes a secret: found only while the app reports its
    /// secrets unlocked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
    /// What its text refers to, each in the one form a reference in rich
    /// text is written in (`tilo_reference::embed`): the system index finds
    /// the entry by what each is called now, not by the title written into
    /// the text, and answers which entries refer to a resource (its
    /// backlinks).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
    /// The picture the entry is about, as its address in the content store:
    /// what the system's image analysis reads, so every app's pictures are
    /// found by the words in them and by what they show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Who alone may find it, when its resource is sealed to its readers (a
    /// direct conversation, an unsent draft): each member as a change's
    /// readers name them (`crate::contract::reader_name`). `None` for
    /// whoever may read the record it was published from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readers: Option<Vec<String>>,
}

/// `text` cut to at most `max` bytes at a character boundary.
fn cut(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        text.truncate(end);
    }
    text
}

/// How a record's rows are read from its JSON form ([`Model::to_json`](crate::Model::to_json)):
/// one row per item of a collection, as the record's own declaration names them. Data, so a kind
/// is a row of a table rather than a search function of its own.
#[derive(Clone, Copy, Debug)]
pub struct RowSpec {
    /// The record field holding the items, each of which is one row.
    pub items: &'static str,
    /// The item fields the row's title is read from, the first holding text.
    pub title: &'static [&'static str],
    /// Other item fields the row is found by, each as written (a list of texts joined).
    pub fields: &'static [&'static str],
    /// The item field that, being true, leaves it out (a removed contact).
    pub skipped: Option<&'static str>,
    /// The kind of thing a row is: its section, and how the shell draws it.
    pub kind: IndexKind,
}

/// The action a row runs, published by the app that shows the record, and what it is told.
#[derive(Clone, Copy, Debug)]
pub struct RowOpen {
    /// The app that publishes the action.
    pub app: &'static str,
    /// The resource it is published at: the one every row runs it at, or `None` for the row's
    /// own published id (`tl:<app>:<resource>`), which a window publishes for what it shows.
    pub resource: Option<&'static str>,
    pub action: &'static str,
    /// Arguments every row runs with.
    pub arguments: &'static [(&'static str, &'static str)],
}

/// Every row `spec` names of `value`, a record's JSON form of the kind `kind`, each opened
/// through `open`.
#[must_use]
pub fn rows(
    value: &serde_json::Value,
    kind: &str,
    spec: &RowSpec,
    open: Option<&RowOpen>,
) -> Vec<IndexEntry> {
    let items = value
        .get(spec.items)
        .and_then(serde_json::Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut found = Vec::new();
    for item in items {
        let Some(id) = item.get("id").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let held = item.get("value").unwrap_or(&serde_json::Value::Null);
        if spec
            .skipped
            .is_some_and(|field| held.get(field).and_then(serde_json::Value::as_bool) == Some(true))
        {
            continue;
        }
        let Some(title) = spec.title.iter().find_map(|path| text_at(held, path)) else {
            continue;
        };
        let fields: Vec<(String, crate::SearchWeight)> = spec
            .fields
            .iter()
            .filter_map(|path| Some((text_at(held, path)?, crate::SearchWeight::Metadata)))
            .collect();
        let anchor = crate::items::item_resource_id_in(
            kind,
            spec.items,
            &crate::Id::from_raw(id.to_owned()),
        );
        let entry = crate::SearchEntry {
            anchor: Some(anchor),
            title,
            fields,
            kind: Some(spec.kind),
            ..crate::SearchEntry::default()
        };
        let Some(mut indexed) = index_entry(&entry, "", &|_| true) else {
            continue;
        };
        if let Some(open) = open {
            let resource = open.resource.map_or_else(
                || format!("tl:{}:{}", open.app, indexed.resource),
                str::to_owned,
            );
            let arguments: std::collections::BTreeMap<String, serde_json::Value> = open
                .arguments
                .iter()
                .map(|(name, value)| {
                    (
                        (*name).to_owned(),
                        serde_json::Value::String((*value).to_owned()),
                    )
                })
                .collect();
            indexed.action = Some(IndexAction {
                app: Some(open.app.to_owned()),
                resource,
                action: open.action.to_owned(),
                arguments,
            });
        }
        found.push(indexed);
    }
    found
}

/// The text at `path` (`emails`, `sync.health`) of `value`: a string, or a list of strings joined
/// as a person reads them. `None` for a path holding nothing to find it by.
fn text_at(value: &serde_json::Value, path: &str) -> Option<String> {
    let mut at = value;
    for key in path.split('.') {
        at = at.get(key)?;
    }
    match at {
        serde_json::Value::String(text) => {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_owned())
        }
        serde_json::Value::Array(items) => {
            let texts: Vec<&str> = items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .collect();
            (!texts.is_empty()).then(|| texts.join(", "))
        }
        _ => None,
    }
}

/// `entries` with one entry per key, in the order each key first appears: an
/// app that publishes several entries about one resource (a note, and each
/// paragraph of it, all opening the note) is one entry the index keeps,
/// found by every text each of them is found by. The first entry of a key
/// says what the row shows; the later ones add their fields (their title
/// where they have none), so a resource is found by what it holds as well
/// as by its name. An index keyed by entry would otherwise keep one of them
/// and lose what the others say.
#[must_use]
pub fn merged_by_key(entries: impl IntoIterator<Item = IndexEntry>) -> Vec<IndexEntry> {
    let mut merged: Vec<IndexEntry> = Vec::new();
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    for entry in entries {
        let Some(&first) = at.get(&entry.key) else {
            at.insert(entry.key.clone(), merged.len());
            merged.push(entry);
            continue;
        };
        let Some(kept) = merged.get_mut(first) else {
            continue;
        };
        let IndexEntry {
            title,
            fields,
            references,
            ..
        } = entry;
        // A later entry's title is what its own fields shorten (a paragraph's
        // first words): counted only where it has none.
        let titled = fields.is_empty().then_some((title, IndexWeight::Body));
        let said = titled.into_iter().chain(fields);
        for (text, weight) in said {
            let text = text.trim();
            if text.is_empty()
                || text == kept.title
                || kept.fields.iter().any(|(held, _)| held == text)
            {
                continue;
            }
            kept.fields.push((text.to_owned(), weight));
        }
        for reference in references {
            if !kept.references.contains(&reference) {
                kept.references.push(reference);
            }
        }
    }
    merged
}

/// The picture `text` names, when it is a content address: what the system's
/// image analysis reads, so a record that keeps a picture is found by the
/// words in it and by what it shows.
#[must_use]
pub fn picture_address(text: &str) -> Option<String> {
    let text = text.trim();
    (text.starts_with("tilo-blob://") || text.starts_with("tilo.content:")).then(|| text.to_owned())
}

/// `entry`, a record's [`SearchEntry`](crate::SearchEntry), as the system index keeps it: keyed by
/// the resource a hit opens, with its short fields. A prose body stays in the app, and a
/// secret-bearing entry carries only its title, secondary line and fields (what the app chose to
/// show of it, never a secret value).
///
/// An entry invokes its own action, else its anchor's `open` where the window publishes one there
/// (`is_item`), else the `open` of `opens`, the resource holding the anchor, told the anchor.
/// `None` for an entry a hit cannot open from outside the app.
///
/// This is the one producer of the index's entries: an app's own binary (its record mode) and the
/// system's own record reader both read their records with their types' [`search`](crate::Resource)
/// and convert them here.
#[must_use]
pub fn index_entry(
    entry: &crate::SearchEntry,
    opens: &str,
    is_item: &dyn Fn(&str) -> bool,
) -> Option<IndexEntry> {
    use crate::SearchWeight;
    let (key, resource, action) = match (&entry.action, &entry.anchor) {
        (Some(address), anchor) => (
            format!("{}\u{1f}{}", address.resource, address.action),
            anchor.clone().unwrap_or_else(|| address.resource.clone()),
            Some(address.clone()),
        ),
        (None, Some(anchor)) => (
            anchor.clone(),
            anchor.clone(),
            (!is_item(anchor)).then(|| {
                tilo_actions::ActionAddress::new(
                    opens,
                    tilo_actions::remote::APPLICATION_OPEN_ACTION,
                )
            }),
        ),
        (None, None) => return None,
    };
    // An item lives in the resource that holds it (a page in its notebook): a search scoped
    // to that resource narrows to it.
    let owner = is_item(&resource).then(|| opens.to_owned());
    let action = action.map(|address| IndexAction {
        resource: address.resource,
        action: address.action,
        app: None,
        arguments: std::collections::BTreeMap::new(),
    });
    let mut fields = Vec::new();
    if !entry.secret && !entry.text.trim().is_empty() {
        fields.push((entry.text.clone(), IndexWeight::Body));
    }
    fields.extend(entry.fields.iter().filter_map(|(text, weight)| {
        let weight = match weight {
            SearchWeight::Title => IndexWeight::Title,
            SearchWeight::Identity => IndexWeight::Identity,
            SearchWeight::Subtitle => IndexWeight::Subtitle,
            SearchWeight::Metadata => IndexWeight::Metadata,
            SearchWeight::Body => IndexWeight::Body,
            SearchWeight::Unranked => return None,
        };
        Some((text.clone(), weight))
    }));
    let subtitle = entry
        .subtitle
        .clone()
        .or_else(|| entry.row.as_ref().and_then(|row| row.subtitle.clone()));
    let icon = entry
        .icon
        .clone()
        .or_else(|| entry.row.as_ref().and_then(|row| row.icon.clone()));
    Some(IndexEntry {
        key,
        resource,
        action,
        owner,
        title: entry.title.clone(),
        subtitle,
        group: entry.group.clone(),
        icon,
        kind: entry.kind,
        people: entry.people.clone(),
        place: entry.place.clone(),
        when: entry.when,
        boost: entry.boost,
        fields,
        secret: entry.secret,
        references: Vec::new(),
        readers: None,
        // A picture's bytes are named by the app that keeps it, in the entry it
        // publishes for search, or in the text a picture's own record holds.
        image: entry.picture.clone().or_else(|| {
            std::iter::once(&entry.text)
                .chain(entry.fields.iter().map(|(text, _)| text))
                .find_map(|text| picture_address(text))
        }),
    })
}

impl IndexEntry {
    /// Whether `reader` (a member, as [`Self::readers`] names them; `None`
    /// for a caller who is no member) may find the entry among what it may
    /// read of its record: anyone may, unless the entry names its readers.
    #[must_use]
    pub fn found_by(&self, reader: Option<&str>) -> bool {
        self.readers.as_ref().is_none_or(|named| {
            reader.is_some_and(|reader| named.iter().any(|name| name == reader))
        })
    }

    /// Whether a hit opens the entry's resource: through the `open` it
    /// names (of the resource itself, or of the one holding it), or its
    /// resource's own when it names no action.
    #[must_use]
    pub fn opens_its_resource(&self) -> bool {
        self.action
            .as_ref()
            .is_none_or(|action| action.action == tilo_actions::remote::APPLICATION_OPEN_ACTION)
    }

    /// Whether a search lists the entry: it opens something — its own resource, or an action of
    /// the app that shows it ([`IndexAction::app`]): a system record's row opens the app that
    /// shows the record, which is not the app that keeps it.
    #[must_use]
    pub fn is_a_hit(&self) -> bool {
        self.opens_its_resource()
            || self
                .action
                .as_ref()
                .is_some_and(|action| action.app.is_some())
    }

    /// The entry within this module's bounds: texts cut, fields capped,
    /// empty fields dropped. `None` for an entry with nothing to find it by
    /// or nothing to open.
    #[must_use]
    pub fn bounded(self) -> Option<Self> {
        let title = cut(self.title.trim().to_owned(), MAX_TEXT_BYTES);
        if title.is_empty()
            || self.resource.is_empty()
            || self.key.is_empty()
            || self.resource.len() > MAX_ID_BYTES
            || self.key.len() > MAX_ID_BYTES
            || self.action.as_ref().is_some_and(|action| {
                [&action.resource, &action.action]
                    .into_iter()
                    .any(|id| id.is_empty() || id.len() > MAX_ID_BYTES)
            })
        {
            return None;
        }
        let short = |text: Option<String>| {
            text.map(|text| cut(text.trim().to_owned(), MAX_TEXT_BYTES))
                .filter(|text| !text.is_empty())
        };
        let person = |person: IndexPerson| {
            (!person.identity.is_empty() && person.identity.len() <= MAX_ID_BYTES).then(|| {
                IndexPerson {
                    name: cut(person.name.trim().to_owned(), MAX_TEXT_BYTES),
                    anchor: cut(person.anchor.trim().to_owned(), MAX_ID_BYTES),
                    ..person
                }
            })
        };
        Some(Self {
            title,
            owner: self.owner.and_then(|owner| {
                (!owner.is_empty() && owner.len() <= MAX_ID_BYTES).then_some(owner)
            }),
            subtitle: short(self.subtitle),
            group: short(self.group),
            icon: short(self.icon),
            people: self
                .people
                .into_iter()
                .filter_map(person)
                .take(MAX_FIELDS)
                .collect(),
            place: self.place.and_then(person),
            fields: self
                .fields
                .into_iter()
                .map(|(text, weight)| (cut(text.trim().to_owned(), MAX_TEXT_BYTES), weight))
                .filter(|(text, _)| !text.is_empty())
                .take(MAX_FIELDS)
                .collect(),
            references: self
                .references
                .into_iter()
                .filter(|reference| !reference.is_empty() && reference.len() <= MAX_ID_BYTES)
                .take(MAX_FIELDS)
                .collect(),
            image: self.image.and_then(|image| {
                (!image.is_empty() && image.len() <= MAX_ID_BYTES).then_some(image)
            }),
            ..self
        })
    }

    /// Every text the entry is found by, with its weight: its title, its
    /// secondary line and its fields.
    pub fn searchable(&self) -> impl Iterator<Item = (&str, IndexWeight)> {
        std::iter::once((self.title.as_str(), IndexWeight::Title))
            .chain(
                self.subtitle
                    .as_deref()
                    .map(|subtitle| (subtitle, IndexWeight::Subtitle)),
            )
            .chain(
                self.fields
                    .iter()
                    .map(|(text, weight)| (text.as_str(), *weight)),
            )
    }
}

/// A change to what one app connection published.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IndexDelta {
    /// Discard what this app published in its slot before applying the rest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset: bool,
    /// Entries new or changed, by their key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upsert: Vec<IndexEntry>,
    /// Keys of entries no longer offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
    /// Whether the app's secrets are unlocked now; `None` says nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets_unlocked: Option<bool>,
}

impl IndexDelta {
    /// The delta as it crosses the broker.
    #[must_use]
    pub fn encode(&self) -> Option<Vec<u8>> {
        serde_json::to_vec(self).ok()
    }

    /// The delta `bytes` encode, within [`MAX_DELTA_BYTES`].
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_DELTA_BYTES {
            return Err(format!(
                "a search index delta takes at most {MAX_DELTA_BYTES} bytes"
            ));
        }
        serde_json::from_slice(bytes).map_err(|error| error.to_string())
    }
}

/// What an app's search source is of now, read every frame: a publication
/// is rebuilt only when it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexState {
    /// Changes whenever the source's entries may have.
    pub generation: u64,
    /// Whether the secrets behind secret-bearing entries are unlocked;
    /// `None` says nothing.
    pub secrets_unlocked: Option<bool>,
}

/// What one route last published, so only what changed is sent again.
#[derive(Clone, Debug, Default)]
pub struct Publisher {
    published: Option<HashMap<String, IndexEntry>>,
    state: Option<IndexState>,
}

impl Publisher {
    /// Forget what was sent: the next publication sends the whole set.
    pub fn reset(&mut self) {
        self.published = None;
        self.state = None;
    }

    /// Whether the source moved since the last publication.
    #[must_use]
    pub fn wants(&self, state: IndexState) -> bool {
        self.state != Some(state)
    }

    /// The deltas, each within [`MAX_DELTA_BYTES`], that bring the index from what this
    /// publisher sent to `entries` at `state`. What they carry counts as sent.
    pub fn publish(&mut self, state: IndexState, entries: Vec<IndexEntry>) -> Vec<IndexDelta> {
        let mut next: BTreeMap<String, IndexEntry> = BTreeMap::new();
        for entry in entries.into_iter().filter_map(IndexEntry::bounded) {
            if next.len() >= MAX_ENTRIES {
                break;
            }
            next.entry(entry.key.clone()).or_insert(entry);
        }
        let reset = self.published.is_none();
        let (upsert, remove): (Vec<IndexEntry>, Vec<String>) = match &self.published {
            None => (next.values().cloned().collect(), Vec::new()),
            Some(before) => (
                next.values()
                    .filter(|entry| before.get(&entry.key) != Some(*entry))
                    .cloned()
                    .collect(),
                {
                    let mut gone: Vec<String> = before
                        .keys()
                        .filter(|key| !next.contains_key(*key))
                        .cloned()
                        .collect();
                    gone.sort_unstable();
                    gone
                },
            ),
        };
        self.published = Some(next.into_iter().collect());
        self.delta(state, reset, upsert, remove)
    }

    /// The deltas that send `upsert` entries, new or changed, and drop `remove` keys, from what
    /// this publisher sent: what a source that knows what moved publishes instead of reading
    /// its whole set again. `None` when what this publisher sent does not cover the change (the
    /// first publication on a route, or a source that never sent the whole set): the caller
    /// publishes the whole set again instead.
    pub fn publish_moved(
        &mut self,
        state: IndexState,
        upsert: Vec<IndexEntry>,
        remove: Vec<String>,
    ) -> Option<Vec<IndexDelta>> {
        let published = self.published.as_mut()?;
        let upsert: Vec<IndexEntry> = upsert
            .into_iter()
            .filter_map(IndexEntry::bounded)
            .filter(|entry| published.get(&entry.key) != Some(entry))
            .collect();
        // The set the whole publication kept has room; one that would grow past it is read
        // whole again, which caps it.
        let added = upsert
            .iter()
            .filter(|entry| !published.contains_key(&entry.key))
            .count();
        if published.len().saturating_add(added) > MAX_ENTRIES {
            return None;
        }
        for entry in &upsert {
            published.insert(entry.key.clone(), entry.clone());
        }
        let mut remove: Vec<String> = remove
            .into_iter()
            .filter(|key| published.remove(key).is_some())
            .collect();
        remove.sort_unstable();
        remove.dedup();
        Some(self.delta(state, false, upsert, remove))
    }

    /// The deltas `upsert` and `remove` make at `state`, once they count as sent.
    fn delta(
        &mut self,
        state: IndexState,
        reset: bool,
        upsert: Vec<IndexEntry>,
        remove: Vec<String>,
    ) -> Vec<IndexDelta> {
        let secrets_moved = self
            .state
            .is_none_or(|before| before.secrets_unlocked != state.secrets_unlocked);
        self.state = Some(state);
        if !reset && upsert.is_empty() && remove.is_empty() && !secrets_moved {
            return Vec::new();
        }
        chunked(IndexDelta {
            reset,
            upsert,
            remove,
            secrets_unlocked: state.secrets_unlocked,
        })
    }
}

/// The encoded length of `value`, for chunking.
fn encoded_len<T: serde::Serialize>(value: &T) -> usize {
    serde_json::to_vec(value).map_or(0, |bytes| bytes.len())
}

/// `delta` as deltas of at most [`MAX_DELTA_BYTES`] each, in order: the
/// first carries the reset, the removals and the lock.
fn chunked(delta: IndexDelta) -> Vec<IndexDelta> {
    // Room left for the envelope and the separators between entries.
    const SLACK: usize = 256;
    let IndexDelta {
        reset,
        upsert,
        remove,
        secrets_unlocked,
    } = delta;
    let mut current = IndexDelta {
        reset,
        upsert: Vec::new(),
        remove: Vec::new(),
        secrets_unlocked,
    };
    let mut used = encoded_len(&current).saturating_add(SLACK);
    let mut out = Vec::new();
    for key in remove {
        let len = encoded_len(&key).saturating_add(1);
        if used.saturating_add(len) > MAX_DELTA_BYTES && !current.remove.is_empty() {
            out.push(std::mem::take(&mut current));
            used = SLACK;
        }
        used = used.saturating_add(len);
        current.remove.push(key);
    }
    for entry in upsert {
        let len = encoded_len(&entry).saturating_add(1);
        if used.saturating_add(len) > MAX_DELTA_BYTES
            && !(current.upsert.is_empty() && current.remove.is_empty())
        {
            out.push(std::mem::take(&mut current));
            used = SLACK;
        }
        used = used.saturating_add(len);
        current.upsert.push(entry);
    }
    out.push(current);
    out
}

/// One resource a search found, as every caller of the one search reads a result: the resource it
/// is about, what it is, and what it reads as. It crosses the wire as a provider's answer to a
/// search asked over its API (`tilo.search#find`).
#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, crate::JsonSchema,
)]
pub struct Found {
    /// The resource's published id: what a caller addresses it by.
    pub resource: String,
    /// Its kind (`tl.so.tilo.notes.Notebook`), as its app publishes it.
    pub kind: String,
    /// Its label, as the person reads it.
    pub label: String,
    /// The action a caller runs to open it, when the result is one a caller
    /// opens: the resource's own (`open` for one that opens itself, a page's
    /// `open-pane`); `None` for a result that is not a resource of an app
    /// (a setting, a file, a command) or one reached another way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// The arguments that open it, by parameter name.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub arguments: serde_json::Map<String, serde_json::Value>,
    /// The resource it shows, where that is not the one its action runs on: a page of Settings
    /// shows a section of the person's settings (`settings/appearance`), and its action opens
    /// Settings at it. A caller that lists resources names the result by this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shows: Option<String>,
    /// The app publishing it, when one does: what a caller names it as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// The record of its app it is in, where the app keeps many records: two PDFs publish
    /// their documents under the same id, and only this says which record a result is of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<String>,
    /// When it was said or happened, in seconds since the Unix epoch, where what its app tells
    /// search says so (a message: when it was written).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<i64>,
    /// The workspace it is in, where the search spans every workspace its caller sees (a
    /// person's own search); `None` where it is the caller's one workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The search's own name for the result: where its app published it from and its key
    /// there, the same for the same result across searches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The line under its label, as its app says it (an entry's subtitle, else the group it
    /// lists it under).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// What it is, where its app keeps something more than a record: an agent, a conversation,
    /// a message, a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<IndexKind>,
    /// Who it shows, the one in front first (a message's sender, a conversation's people), each
    /// by what the workspace calls them now; empty where the caller may read no name for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<IndexPerson>,
    /// Where it is, by what that is called now: the conversation a message sits in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The named icon its app gave it (a lucide kebab name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// How well it matched, on the ranking's own scale: higher is better.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<i32>,
    /// Whether it opens as the item its app keeps, which the app draws as its own list draws it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub item: bool,
    /// Whether it is a secret its app keeps locked: nothing of it shows but its app, opened to
    /// unlock it ([`Found::app`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// The app that publishes the action choosing it runs, where it is not the app that published
    /// the result: a system record's row opens the app that shows the record (Settings for a
    /// device), which is not the app that keeps it. `None` for the result's own app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opener: Option<String>,
}

/// The kind of a result that is a file of the workspace's folder: its [`Found::resource`] is the
/// file's path there (`legal/contract.txt`), which a computer that logged in has below the
/// workspace's folder.
pub const FOUND_FILE: &str = "file";

/// The kind of a result that is a file in the home folder of the computer the device's person
/// sits at: its [`Found::resource`] is the file's `file://` address there, which opens where the
/// host opens files. Only the session that runs as that person reads the folder
/// (the session that runs as that person).
pub const FOUND_HOME_FILE: &str = "home-file";

/// [`FOUND_HOME_FILE`] for a folder.
pub const FOUND_HOME_FOLDER: &str = "home-folder";

/// The kind of a result that is a window on a workspace's layout: it opens by the layout's
/// `activate`, told the window.
pub const FOUND_WINDOW: &str = "window";

/// The kind of a result that is an app the device has installed: it opens by the app's own
/// `open`. A locked app's unlock result is of this kind too ([`Found::locked`]).
pub const FOUND_APP: &str = "app";

/// The kind of a result that is a page of Settings, or a setting on one.
pub const FOUND_SETTINGS: &str = "settings";

#[cfg(test)]
mod tests {
    #[test]
    fn a_content_address_is_a_picture_and_a_name_is_not() {
        assert_eq!(
            super::picture_address("tilo-blob://abc.def"),
            Some("tilo-blob://abc.def".to_owned())
        );
        assert_eq!(
            super::picture_address("tilo.content:abc"),
            Some("tilo.content:abc".to_owned())
        );
        assert_eq!(super::picture_address("A dog on a beach"), None);
        assert_eq!(super::picture_address(""), None);
    }

    use super::*;

    fn entry(key: &str, title: &str) -> IndexEntry {
        IndexEntry {
            key: key.into(),
            resource: key.into(),
            action: None,
            title: title.into(),
            subtitle: None,
            group: None,
            icon: None,
            boost: 0,
            fields: Vec::new(),
            secret: false,
            references: Vec::new(),
            ..IndexEntry::default()
        }
    }

    fn state(generation: u64) -> IndexState {
        IndexState {
            generation,
            secrets_unlocked: None,
        }
    }

    tilo_test_env::scenario! {
        fn a_search_index_is_published_in_bounded_deltas;

        phase a_publisher_sends_the_whole_set_once_then_only_what_changed;
        {
            let mut publisher = Publisher::default();
            let first = publisher.publish(state(1), vec![entry("a", "Alpha"), entry("b", "Beta")]);
            assert_eq!(first.len(), 1);
            assert!(first[0].reset);
            assert_eq!(first[0].upsert.len(), 2);

            assert!(!publisher.wants(state(1)));
            let changed = publisher.publish(state(2), vec![entry("a", "Alpha 2"), entry("c", "Gamma")]);
            assert_eq!(changed.len(), 1);
            assert!(!changed[0].reset);
            let keys: Vec<&str> = changed[0]
                .upsert
                .iter()
                .map(|entry| entry.key.as_str())
                .collect();
            assert_eq!(keys, ["a", "c"]);
            assert_eq!(changed[0].remove, ["b"]);

            let same = publisher.publish(state(3), vec![entry("a", "Alpha 2"), entry("c", "Gamma")]);
            assert!(same.is_empty(), "nothing changed, nothing is sent");

            publisher.reset();
            let again = publisher.publish(state(3), vec![entry("a", "Alpha 2")]);
            assert!(again[0].reset, "a new route gets the whole set again");
        }

        phase a_lock_change_alone_is_published;
        {
            let mut publisher = Publisher::default();
            let unlocked = IndexState {
                generation: 1,
                secrets_unlocked: Some(true),
            };
            publisher.publish(unlocked, vec![entry("a", "Alpha")]);
            let locked = IndexState {
                secrets_unlocked: Some(false),
                ..unlocked
            };
            assert!(publisher.wants(locked));
            let deltas = publisher.publish(locked, vec![entry("a", "Alpha")]);
            assert_eq!(deltas.len(), 1);
            assert_eq!(deltas[0].secrets_unlocked, Some(false));
            assert!(deltas[0].upsert.is_empty());
        }

        phase a_large_set_crosses_in_bounded_deltas;
        {
            let mut publisher = Publisher::default();
            let long = "x".repeat(MAX_TEXT_BYTES);
            let entries: Vec<IndexEntry> = (0..4_000)
                .map(|at| IndexEntry {
                    subtitle: Some(long.clone()),
                    ..entry(&format!("item-{at}"), &long)
                })
                .collect();
            let deltas = publisher.publish(state(1), entries);
            assert!(deltas.len() > 1);
            assert!(deltas[0].reset);
            assert!(deltas.iter().skip(1).all(|delta| !delta.reset));
            assert_eq!(
                deltas.iter().map(|delta| delta.upsert.len()).sum::<usize>(),
                4_000
            );
            for delta in &deltas {
                let bytes = delta.encode().expect("encodes");
                assert!(bytes.len() <= MAX_DELTA_BYTES);
                assert_eq!(IndexDelta::decode(&bytes).expect("decodes"), *delta);
            }
        }

        phase entries_are_bounded_and_need_something_to_open;
        {
            let long = "é".repeat(MAX_TEXT_BYTES);
            let bounded = IndexEntry {
                fields: (0..100)
                    .map(|at| (format!("field {at}"), IndexWeight::Metadata))
                    .collect(),
                ..entry("a", &long)
            }
            .bounded()
            .expect("kept");
            assert!(bounded.title.len() <= MAX_TEXT_BYTES);
            assert_eq!(bounded.fields.len(), MAX_FIELDS);
            assert!(entry("", "Nothing to open").bounded().is_none());
            assert!(entry("a", "   ").bounded().is_none());
        }
    }
}
