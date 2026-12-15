//! "Join a workspace…" on every host: the public workspaces a person can join, the way chat apps
//! let people browse and join servers, and what pressing one does.
//!
//! The sites this computer knows list workspaces in their directories, the site's own community
//! workspace first: each with its name, what it is, who is in it now and how lively it is, and Join
//! (Open once this computer holds it). What a site lists and what its server grants is
//! [`tilo_workspace_directory`]'s; what is the host's own — its site, the person a join is made as,
//! the workspaces it holds and what joining one gives it — is its [`Host`]. The session publishes
//! the directory as `desktop:workspace-directory` in the person's words, and the shell draws it
//! (`apps/tl/shell/directory.tl`): what the person types narrows the list there, and Enter hands it
//! to [`DirectoryEffect::Look`], which looks a site up or takes a link or an invitation code.

use std::cell::RefCell;

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_device_surfaces::overlays::{DirectoryFace, DirectoryListing, DirectoryWords};
use tilo_notifications_service::centre::NotificationIconKind;
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_core::desktop::overlays::{Overlays, Part};
use tilo_startup_metrics::JOIN_FLOW_TARGET;
use tilo_workspace_directory::Person;

use crate::i18n::{t, words};
use crate::platform::notice::{Notice, Notices};

mod store;
mod view;

pub use store::{Joined, Store, Wake};
pub use tilo_device_surfaces::overlays::DirectoryEffect;
pub use view::Held;

/// The directory's resource in the session's catalogue.
pub const WORKSPACE_DIRECTORY: &str = "desktop:workspace-directory";

/// Faces a row shows before the rest are counted as "+N".
const FACES_SHOWN: usize = 4;

/// The directory as the session publishes it: the public workspaces a person may join.
#[derive(tilo_resource::Row)]
#[row(
    kind = "desktop.workspace-directory",
    label = "Join a workspace",
    effects = DirectoryEffect
)]
pub struct WorkspaceDirectoryReading;

/// What a listing's button does now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListingAction {
    #[default]
    Join,
    /// This computer holds it already.
    Open,
    /// Joining it is on its way.
    Joining,
    /// The last join failed; pressing tries again.
    TryAgain,
}

/// One public workspace, as the directory lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// What it is joined and found again by.
    pub key: String,
    pub name: String,
    /// What it is, or the host listing it when it says nothing.
    pub about: String,
    /// What the search matches besides its name and what it is: its host.
    pub host: String,
    /// Whose own workspace it is, for a site's community workspace.
    pub tag: Option<String>,
    /// How lively it is, or why the last join failed: the row's secondary line.
    pub activity: String,
    /// How many belong, in the row's column; `None` when it says nothing.
    pub members: Option<String>,
    /// The role people who join get, as its button describes it.
    pub joins_as: String,
    /// Who is in it now: names and identities, and how many in all.
    pub here: Vec<(String, String)>,
    pub here_count: usize,
    pub action: ListingAction,
    /// Its button waits: another join is running.
    pub waiting: bool,
}

impl Listing {
    /// Whether the search `query` names this listing: its name, what it is, or the host listing
    /// it.
    #[must_use]
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || [&self.name, &self.about, &self.host]
                .iter()
                .any(|field| field.to_lowercase().contains(&query))
    }
}

/// Where the list stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Asking the directories.
    #[default]
    Loading,
    Listed,
    /// No directory answered; why.
    Failed(String),
}

/// What the directory shows: plain data the session keeps current.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Directory {
    pub status: Status,
    pub listings: Vec<Listing>,
    /// What became of the last join or read, when it went wrong.
    pub note: Option<String>,
}

/// What a site's failure says to the person: the directory's own words where it has them.
#[must_use]
pub fn said(error: &tilo_workspace_directory::SiteError) -> String {
    match error {
        tilo_workspace_directory::SiteError::Said(key) => t(key),
        tilo_workspace_directory::SiteError::Plain(text) => text.clone(),
    }
}

/// The directory as it stands over the desktop: whether it is up, what it lists, and what the
/// person or an agent asked of it since the session last looked.
pub struct Sheet {
    overlays: Overlays,
    directory: RefCell<Directory>,
    asked: RefCell<Vec<DirectoryEffect>>,
}

impl Sheet {
    pub(crate) fn new(overlays: Overlays) -> Self {
        Self {
            overlays,
            directory: RefCell::default(),
            asked: RefCell::default(),
        }
    }

    /// Whether the directory stands over the desktop.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.overlays.is_open(Part::Directory)
    }

    /// What the directory lists now.
    #[must_use]
    pub fn directory(&self) -> Directory {
        self.directory.borrow().clone()
    }

    /// Show `directory`.
    pub(crate) fn show(&self, directory: Directory) {
        *self.directory.borrow_mut() = directory;
    }

    pub(crate) fn open(&self) {
        self.overlays.open(Part::Directory, None);
    }

    pub(crate) fn close(&self) {
        self.overlays.close(Part::Directory);
    }

    /// The requests made since the session last asked, oldest first.
    fn take_asked(&self) -> Vec<DirectoryEffect> {
        std::mem::take(&mut *self.asked.borrow_mut())
    }

    /// The directory as one of the session's services: its reading and its actions.
    pub(crate) fn served(self: &std::rc::Rc<Self>) -> Served {
        Served {
            sheet: std::rc::Rc::clone(self),
            published: Value::Null,
        }
    }
}

/// The directory as one of the session's services.
pub(crate) struct Served {
    sheet: std::rc::Rc<Sheet>,
    published: Value,
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<DirectoryEffect>(
            tilo_resource::LiveRow::typed::<WorkspaceDirectoryReading>(
                WORKSPACE_DIRECTORY,
                t("session-resource-workspace-directory"),
            )
            .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == WORKSPACE_DIRECTORY).then(|| reading(&shown(&self.sheet)))
    }

    fn poll(&mut self) -> bool {
        let now = reading(&shown(&self.sheet));
        if now == self.published {
            return false;
        }
        self.published = now;
        true
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != WORKSPACE_DIRECTORY {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let effect = decode::<DirectoryEffect>(&self.resources(), resource, action, arguments)?;
        if effect == DirectoryEffect::Done {
            // Its own close: the card leaves the screen at once.
            self.sheet.close();
        }
        self.sheet.asked.borrow_mut().push(effect);
        Ok(Started::Done(ActionOutput::default()))
    }
}

/// The directory as it reads.
#[derive(serde::Serialize)]
struct Shown {
    open: bool,
    status: &'static str,
    failed: Option<String>,
    note: Option<String>,
    listings: Vec<DirectoryListing>,
    words: DirectoryWords,
}

fn shown(sheet: &Sheet) -> Shown {
    let open = sheet.is_open();
    let directory = sheet.directory.borrow();
    let (status, failed) = match &directory.status {
        Status::Loading => ("loading", None),
        Status::Listed => ("listed", None),
        Status::Failed(why) => ("failed", Some(why.clone())),
    };
    Shown {
        open,
        status,
        failed,
        note: directory.note.clone(),
        listings: if open {
            directory.listings.iter().map(listing).collect()
        } else {
            Vec::new()
        },
        words: DirectoryWords {
            title: t("directory-title"),
            search: t("directory-search"),
            link_or_code: t("directory-link-or-code"),
            loading: t("directory-loading"),
            failed_title: t("directory-failed-title"),
            try_again: t("directory-try-again"),
            empty_title: t("directory-empty-title"),
            empty: t("directory-empty"),
            no_match_title: words("directory-no-match-title", &[("query", "{query}")]),
            no_match: t("directory-no-match"),
        },
    }
}

/// One row: its mark, name and what it is, who is here now, and its button.
fn listing(listing: &Listing) -> DirectoryListing {
    let (label, named) = match listing.action {
        ListingAction::Open => ("directory-open", "directory-open-named"),
        ListingAction::Joining => ("directory-joining", "directory-joining-named"),
        ListingAction::TryAgain => ("directory-try-again", "directory-join-named"),
        ListingAction::Join => ("directory-join", "directory-join-named"),
    };
    let faces = listing.here.len().min(FACES_SHOWN);
    // The count of who is here only counts past faces: a listing that says how many are here but
    // draws none (a host that keeps no faces) leaves it to its activity line, which says it in
    // words.
    let extra = listing
        .here_count
        .max(listing.here.len())
        .saturating_sub(faces);
    DirectoryListing {
        key: listing.key.clone(),
        name: listing.name.clone(),
        about: listing.about.replace('\n', " "),
        host: listing.host.clone(),
        tag: listing.tag.clone(),
        activity: listing.activity.clone(),
        members: listing.members.clone(),
        joins_as: listing.joins_as.clone(),
        here: listing
            .here
            .iter()
            .take(faces)
            .map(|(name, identity)| DirectoryFace {
                name: name.clone(),
                identity: identity.clone(),
            })
            .collect(),
        more: (faces > 0 && extra > 0)
            .then(|| words("directory-here-more", &[("count", &extra.to_string())])),
        button: t(label),
        button_named: words(named, &[("name", &listing.name)]),
        opens: listing.action == ListingAction::Open,
        primary: listing.action != ListingAction::Open,
        enabled: !listing.waiting && listing.action != ListingAction::Joining,
    }
}

/// What the directory asks of the host it runs on. Each `Err` is the sentence the directory says.
pub trait Host {
    /// The site whose directory is listed when the person named none.
    fn site(&self) -> Option<url::Url>;
    /// The person a join is made as.
    fn person(&self) -> Result<Person, String>;
    /// The workspaces this host holds, each by the key the directory opens it with.
    fn held(&self) -> Vec<Held>;
    /// Go to the held workspace `key`.
    fn open(&self, key: &str) -> Result<(), String>;
    /// Give this host the workspace a join was granted.
    fn add(&self, joined: &Joined) -> Result<(), String>;
}

/// What the directory shows: the workspaces this host holds, and what the sites' directories
/// list.
pub(crate) fn view(store: &Store, host: &dyn Host) -> Directory {
    store.view(&host.held())
}

/// Show the workspaces this host may join or open: the ones it holds, and what the sites'
/// directories list.
pub fn open(sheet: Option<&Sheet>, store: &Store, host: &dyn Host) {
    let Some(sheet) = sheet else {
        return;
    };
    store.set_note(None);
    sheet.show(view(store, host));
    sheet.open();
    store.read(host.site(), None);
}

/// Carry out what the directory asked: reading a site's directory again, joining a public
/// workspace, opening one this host holds, and closing it.
///
/// Choosing Join (or Open) closes the directory as soon as the choice has started: what became of
/// it — the workspace opening, or joining it, or a refusal — is shown where the person now is, a
/// banner, rather than a sheet left behind.
pub fn follow(sheet: Option<&Sheet>, store: &Store, notices: &dyn Notices, host: &dyn Host) {
    let answered = store.answered();
    // What the person pressed goes first, so a listing joined through its entry is added in the
    // same pass.
    if let Some(sheet) = sheet {
        carry_out(sheet, store, host);
    }
    // A host set up to join one workspace joins it with nobody at the directory: what was granted
    // is taken and added whether or not the directory is open.
    for joined in store.take_joined() {
        match host.add(&joined) {
            Ok(()) => {
                // The person lands in the workspace they joined, once what it holds is here. A join
                // whose slot is still being admitted leaves the directory up, saying so, and the
                // "you joined" note is posted when the host admits it, not before.
                if let Some(sheet) = sheet
                    && !store.settling()
                    && store.joining().is_none()
                {
                    sheet.close();
                }
                if !store.settling() {
                    joined_notice(notices, &joined.name);
                }
            }
            Err(error) => {
                tracing::warn!(%error, workspace = %joined.granted.workspace, "a joined workspace was not added");
                tracing::info!(
                    target: JOIN_FLOW_TARGET,
                    workspace = %joined.granted.workspace,
                    name = %joined.name,
                    %error,
                    outcome = "not made",
                    "join: the shell would not make the workspace, so nothing was joined"
                );
                store.failing(words(
                    "directory-join-failed",
                    &[("name", &joined.name), ("error", &error)],
                ));
            }
        }
        if let Some(sheet) = sheet {
            sheet.show(view(store, host));
        }
    }
    // A join the person chose closed the directory when it started, so one that failed is said
    // where the person is now.
    for said in store.take_failures_to_say() {
        failure_notice(notices, &said);
    }
    if answered && let Some(sheet) = sheet {
        sheet.show(view(store, host));
    }
}

/// Carry out what the person pressed in the directory `sheet` shows.
fn carry_out(sheet: &Sheet, store: &Store, host: &dyn Host) {
    for effect in sheet.take_asked() {
        match effect {
            DirectoryEffect::Join { key } => join_listed(sheet, store, host, &key),
            DirectoryEffect::Open { key } => open_listed(sheet, store, host, &key),
            DirectoryEffect::Look { text } => look(sheet, store, host, &text),
            DirectoryEffect::LinkOrCode { text } => {
                // A link or a code the person pasted joins at once: what it is decides where, and
                // the directory says so until it lands.
                if let Err(error) = host.person().and_then(|person| store.take(&text, &person)) {
                    store.set_note(Some(error));
                }
                sheet.show(view(store, host));
            }
            DirectoryEffect::Refresh => {
                store.read(host.site(), None);
                sheet.show(view(store, host));
            }
            DirectoryEffect::ClearNote => {
                store.set_note(None);
                sheet.show(view(store, host));
            }
            DirectoryEffect::Done => sheet.close(),
        }
    }
}

/// Enter in the search: a site is asked what it lists, and a search one workspace answers takes
/// it, opening it when this host holds it and joining it otherwise.
fn look(sheet: &Sheet, store: &Store, host: &dyn Host, text: &str) {
    if let Some(site) = typed_site(text) {
        // The directory says it is being read until the worker answers.
        store.read(host.site(), Some(site));
        sheet.show(view(store, host));
        return;
    }
    if text.trim().is_empty() {
        return;
    }
    let only: Vec<_> = sheet
        .directory()
        .listings
        .into_iter()
        .filter(|listing| listing.matches(text))
        .collect();
    let [only] = only.as_slice() else {
        tracing::debug!(%text, "the workspace directory looks up a site, a link or a code");
        return;
    };
    if only.action == ListingAction::Open {
        open_listed(sheet, store, host, &only.key);
    } else {
        join_listed(sheet, store, host, &only.key);
    }
}

/// Go to the workspace `key` names, which this host holds, and be done with the directory. A
/// workspace the host no longer admits is said where the person picked it, and the directory stays
/// up to pick another.
fn open_listed(sheet: &Sheet, store: &Store, host: &dyn Host, key: &str) {
    if let Err(error) = host.open(key) {
        tracing::warn!(%error, %key, "workspace directory open");
        store.set_note(Some(error));
        sheet.show(view(store, host));
        return;
    }
    sheet.close();
}

/// Join the listing `key` names, one join at a time: the row joining says so, and pressing it again
/// says it is on its way.
fn join_listed(sheet: &Sheet, store: &Store, host: &dyn Host, key: &str) {
    let Some(listing) = store.listing(key) else {
        // The row was drawn from a list a later read replaced: answer the press, rather than leave
        // the row saying nothing.
        store.set_note(Some(t("directory-listing-gone")));
        sheet.show(view(store, host));
        return;
    };
    match store.joining() {
        Some(joining) if joining == key => {
            store.set_note(Some(words(
                "directory-already-joining",
                &[("name", &listing.entry.name)],
            )));
        }
        // One join at a time: the first is still on its way.
        Some(_) => return,
        // The join is on its way: the directory is done with it, and the person is told when it
        // lands (or why it did not).
        None => match store.join(key, &listing) {
            Ok(()) => {
                sheet.close();
                return;
            }
            Err(error) => store.set_note(Some(error)),
        },
    }
    sheet.show(view(store, host));
}

/// Say the workspace `name` is theirs now, or no longer, in `words`' own: marked as the
/// workspace's news.
pub(crate) fn workspace_notice(notices: &dyn Notices, words: (&str, Option<&str>), name: &str) {
    let (title, body) = words;
    let name = tilo_session_core::desktop::names::workspace(name);
    notices.show(
        &Notice::new(
            String::new(),
            1,
            tilo_session_core::desktop::i18n::t_args(title, &[("name", name.into())]),
            body.map(tilo_session_core::desktop::i18n::t)
                .unwrap_or_default(),
        )
        .about(NotificationIconKind::Workspace),
    );
}

/// Confirm the person joined `name` once the workspace is open.
pub(crate) fn joined_notice(notices: &dyn Notices, name: &str) {
    workspace_notice(notices, ("session-joined-workspace", None), name);
}

/// Tell the person `name`'s join is still trying to reach the device that keeps it: a report,
/// not a failure, and the join goes on.
pub(crate) fn still_reaching_notice(notices: &dyn Notices, name: &str) {
    workspace_notice(notices, ("session-join-still-reaching", None), name);
}

/// Say this device holds the workspace `name` but `host` , its host, has not taken it in yet: a
/// machine copied from one of the person's devices is a device of its own, and its apps take part
/// in nothing there until the host admits it, which it does once it can reach it. Only a device's
/// session holds workspaces of its own to say this of.
#[cfg(target_os = "linux")]
pub(crate) fn awaiting_notice(notices: &dyn Notices, name: &str, host: &str) {
    notices.show(
        &Notice::new(
            String::new(),
            1,
            tilo_session_core::desktop::i18n::t_args(
                "session-awaiting-admission",
                &[("name", name.into())],
            ),
            tilo_session_core::desktop::i18n::t_args(
                "session-awaiting-admission-body",
                &[("name", name.into()), ("host", host.into())],
            ),
        )
        .about(NotificationIconKind::Workspace),
    );
}

/// Say a join the person chose did not happen, and why, where they are: the workspace directory's
/// own sentence, as a banner.
fn failure_notice(notices: &dyn Notices, said: &str) {
    notices.show(&Notice::new(
        String::new(),
        2,
        tilo_session_core::desktop::i18n::t("session-join-failed-title"),
        said,
    ));
}

/// The site `text` names, when what was typed into the search is one: a word that is no address
/// looks at the list instead.
fn typed_site(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && text.contains('.') && !text.chars().any(char::is_whitespace))
        .then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::{Notice, Notices, still_reaching_notice};

    /// The person's notifications, recorded as a host shows them.
    #[derive(Default)]
    struct Shown(RefCell<Vec<Notice>>);

    impl Notices for Shown {
        fn show(&self, notice: &Notice) {
            self.0.borrow_mut().push(notice.clone());
        }

        fn withdraw(&self, _: &str) {}
    }

    /// A join still being reached says so, naming what it waits for and what will open it.
    #[test]
    fn a_join_still_being_reached_says_what_it_waits_for() {
        let shown = Shown::default();
        still_reaching_notice(&shown, "Lounge");
        let shown = shown.0.borrow();
        assert_eq!(shown.len(), 1, "it is said once");
        let title = &shown[0].title;
        assert!(title.contains("Still trying to reach"), "{title}");
        assert!(title.contains("Lounge"), "{title}");
        assert!(
            title.contains("the device that keeps it"),
            "the words name what is waited for: {title}"
        );
    }
}
