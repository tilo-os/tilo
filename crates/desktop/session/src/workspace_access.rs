//! The workspace's grants, as a view reads them: who and which apps may reach what, who gave each
//! of those, and the one action that takes a grant back.
//!
//! The reading is the one list every view of access draws: Files shows the grants that reach the
//! file or folder it has in front, and Settings shows every file and folder one app can reach.
//! Each entry says the app it is for, the workspace it is in and the host path of the file or
//! folder its node is, so a view matches it to the thing in front without a second list kept
//! anywhere. The files people chose for apps outside any workspace are entries of the same list
//! ([`tilo_dialogs::chosen`]), marked as the device's own.
//!
//! Revoking runs the actions that already take a grant back: a workspace grant is written into
//! the workspace's governance as the person who gave it (the same change the chooser writes when
//! it grants one), and a device-record choice is dropped from the device's record of chosen
//! files. Nothing here is a second place grants are kept.
//!
//! `known` says whether a workspace was read at all: a desktop that has not opened one yet says
//! it cannot check, never that no app was given anything.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::followed_resource::FollowedResource;
use serde_json::{Map, Value};
use tilo_action_policy::Grantee;
use tilo_actions::{ApiError, ResourceSpec};
use tilo_app::tilo_workspace_emoji::{
    EmojiImage, WorkspaceEmoji as EmojiRecord, workspace_emoji as emoji_actions,
};
use tilo_desktop_model::Workspace;
use tilo_dialogs::chosen::{AppKey, ChosenTable, Kind as ChosenKind};
use tilo_lock::MutexRecover as _;
use tilo_service::{Service, Started};
use tilo_session_client::daemon_documents::DaemonShell;
use tilo_session_client::daemon_documents::DaemonWritesFeed;
use tilo_session_core::desktop::authority::WorkspaceAuthority as _;
use tilo_session_core::desktop::host::chrome::ChromeIntent;
use tilo_session_core::desktop::host::contract::DesktopAsk;
use tilo_session_core::desktop::state::DesktopHandle;
use tilo_session_core::desktop::workspace_settings::{
    AppDirectory, apply_revoke, listed_permissions, may_revoke,
};
use tilo_ui_base::workspace_emoji::{Small, make_small};

use crate::i18n::t;
use crate::workspace_view::WorkspaceView;

/// The workspace's grants in the session's catalogue, as the Workspace package's root.
pub(crate) const RESOURCE: &str = "workspace/access";

/// The action that takes a grant or a device-record choice back, by its id: what a test names the
/// published verb by.
#[cfg(test)]
pub(crate) const REVOKE: &str = "revoke";

/// The action that lets an app reach outside the workspace through one capability, or stops it.
#[cfg(test)]
pub(crate) const SET_OUTSIDE: &str = "set-outside";

/// The action that lets an app drive one of the person's devices, or takes that back.
#[cfg(test)]
pub(crate) const SET_DRIVE: &str = "set-drive";

/// The action that gives a member another role, by its id.
#[cfg(test)]
pub(crate) const SET_ROLE: &str = "set-role";

/// The action that removes a member, by its id.
#[cfg(test)]
pub(crate) const REMOVE_MEMBER: &str = "remove-member";

/// What the workspace's access list offers: taking a grant or a chosen file back, and turning
/// one of an app's outside capabilities off or back on.
#[derive(Clone, Debug, PartialEq, tilo_resource::Effect)]
#[effect(operation = "workspace.access")]
pub enum AccessEffect {
    /// Take back a grant or a chosen file, by its id.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-revoke")]
    Revoke {
        /// The grant or chosen file to take back.
        #[param("The grant or chosen file to take back.")]
        id: String,
    },
    /// Let an app reach outside the workspace through one of its declared capabilities, or stop
    /// it: turning it off writes the denial the workspace's policy decides by.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-set-outside")]
    SetOutside {
        /// The workspace whose grant it is, by its id.
        #[param("The workspace whose grant it is, by its id.")]
        workspace: String,
        /// The app, by its package id.
        #[param("The app, by its package id.")]
        app: String,
        /// The capability, as the app's package declares it (`smtp.send`).
        #[param("The capability, as the app's package declares it.")]
        capability: String,
        /// Whether the app may carry it out.
        #[param("Whether the app may carry it out.")]
        allowed: bool,
    },
    /// Let an app drive one of the person's devices, for reads or for every kind of action, or
    /// take that back: the ordinary grant on the device's node the device decides calls from the
    /// person's other devices through the app by. It needs its person attending: an app that asks
    /// for it (Remote, the first time it is to use a device) raises the system's own question,
    /// and the person's yes is what writes the grant.
    #[effect(kind = "outside", attended)]
    #[effect(label = "session-access-set-drive")]
    SetDrive {
        /// The workspace whose grant it is, by its id.
        #[param("The workspace whose grant it is, by its id.")]
        workspace: String,
        /// The app, by its package id.
        #[param("The app, by its package id.")]
        app: String,
        /// The device, by its key in hex.
        #[param("The device, by its key in hex.")]
        device: String,
        /// `read` for what only reads, `all` for every kind of action.
        #[param("read for what only reads, all for every kind of action")]
        kinds: String,
        /// Whether the app may drive the device.
        #[param("Whether the app may drive the device.")]
        allowed: bool,
    },
    /// Give a member of the workspace in front another role.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-set-role")]
    SetRole {
        /// The member, by their person id in the list.
        #[param("The member, by their person id in the list.")]
        person: String,
        /// `viewer`, `commenter`, `editor` or `moderator`.
        #[param("viewer, commenter, editor or moderator")]
        role: String,
    },
    /// Remove a member from the workspace in front.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-remove-member")]
    RemoveMember {
        /// The member, by their person id in the list.
        #[param("The member, by their person id in the list.")]
        person: String,
    },
    /// Have the next app open a kind of file or link for everyone in the workspace in front.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-next-default")]
    NextDefault {
        /// The kind, by the key the list names it (`ext:pdf`).
        #[param("The kind of file or link, by the key the list names it.")]
        resource: String,
    },
    /// Have the next app open a kind of file or link for you in the workspace in front.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-next-personal-default")]
    NextPersonalDefault {
        /// The kind, by the key the list names it (`ext:pdf`).
        #[param("The kind of file or link, by the key the list names it.")]
        resource: String,
    },
    /// Create a workspace-defined role, or rename one.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-define-role")]
    DefineRole {
        /// The role's stable key, or empty to create one.
        #[param("The role's stable key, or empty to create one.")]
        role: String,
        /// What the role is called.
        #[param("What the role is called.")]
        name: String,
    },
    /// Give a member a workspace-defined role, or take it back.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-set-custom-role")]
    SetCustomRole {
        /// The member, by their person id.
        #[param("The member, by their person id.")]
        person: String,
        /// The custom role, by its key.
        #[param("The custom role, by its key.")]
        role: String,
        /// Whether they hold it.
        #[param("Whether they hold it.")]
        assigned: bool,
    },
    /// Remove a workspace-defined role and its rules.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-remove-custom-role")]
    RemoveCustomRole {
        /// The custom role, by its key.
        #[param("The custom role, by its key.")]
        role: String,
    },
    /// Set who may read or change a published document, its app's documents, or the workspace's.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-set-document-access")]
    SetDocumentAccess {
        /// `everyone`, `role:<key>`, or `member:<person id>`.
        #[param("everyone, role:<key>, or member:<person id>")]
        who: String,
        /// The app that publishes the document, or empty for the workspace's own default.
        #[param("The app that publishes the document, or empty for the workspace's own.")]
        app: String,
        /// The document key, or the app whose default to set when app is empty.
        #[param("The document key, or the app whose default to set when app is empty.")]
        document: String,
        /// `inherit`, `no-access`, `view`, or `edit`.
        #[param("inherit, no-access, view, or edit")]
        rule: String,
    },
    /// Answer what an agent may do of one kind of action in one app.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-set-agent-answer")]
    SetAgentAnswer {
        /// The agent, by its id.
        #[param("The agent, by its id.")]
        agent: String,
        /// The person it works for, by their person id.
        #[param("The person it works for, by their person id.")]
        person: String,
        /// The app, by its package id.
        #[param("The app, by its package id.")]
        app: String,
        /// `read`, `change` or `outside`.
        #[param("read, change or outside")]
        kind: String,
        /// `allow`, `ask`, `deny`, or empty to follow its admission again.
        #[param("allow, ask, deny, or empty to follow its admission again.")]
        answer: String,
    },
    /// Let an agent use one device's own services (its settings, its windows, its terminals), or
    /// keep it off them: the device's person answers for it, and a denial stands whenever the
    /// agent is admitted again.
    #[effect(kind = "outside", tag = tilo_actions::PERSON_ANSWERS_TAG)]
    #[effect(label = "session-access-set-agent-device")]
    SetAgentDevice {
        /// The grant, by its id as the list names it.
        #[param("The grant, by its id as the list names it.")]
        id: String,
        /// Whether the agent may use the device.
        #[param("Whether the agent may use the device.")]
        allowed: bool,
    },
    /// Add a picture as one of the workspace's emoji, shrunk to what one keeps.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-add-emoji")]
    AddEmoji {
        /// What the emoji is called, without colons; its file's name when empty.
        #[param("What the emoji is called, without colons; its file's name when empty.")]
        name: String,
        /// The picture on this device, as a path or a file: URL.
        #[param("The picture on this device, as a path or a file: URL.")]
        path: String,
    },
    /// Remove one of the workspace's emoji.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-remove-emoji")]
    RemoveEmoji {
        /// The emoji, by its name.
        #[param("The emoji, by its name.")]
        name: String,
    },
    /// Return an agent's answers in one app to its admission's.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-reset-agent-answers")]
    ResetAgentAnswers {
        /// The agent, by its id.
        #[param("The agent, by its id.")]
        agent: String,
        /// The person it works for, by their person id.
        #[param("The person it works for, by their person id.")]
        person: String,
        /// The app, by its package id.
        #[param("The app, by its package id.")]
        app: String,
    },
    /// Stop always allowing an agent one action, so it asks the person first again.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-reset-agent-exception")]
    ResetAgentException {
        /// The agent, by its id.
        #[param("The agent, by its id.")]
        agent: String,
        /// The person it works for, by their person id.
        #[param("The person it works for, by their person id.")]
        person: String,
        /// The app, by its package id.
        #[param("The app, by its package id.")]
        app: String,
        /// The kind of the action it always may do: `read`, `change` or `outside`.
        #[param("read, change or outside")]
        kind: String,
        /// The action, by its id.
        #[param("The action, by its id.")]
        action: String,
    },
    /// Give someone in the workspace a permission beyond their role, for as long as it lasts.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-grant")]
    Grant {
        /// Who it is for: `member:<person id>`, `agent:<agent id>` or `app:<app id>`.
        #[param("member:<person id>, agent:<agent id> or app:<app id>")]
        subject: String,
        /// What it allows, by its key: `network`, `read-files` or `edit-files`.
        #[param("network, read-files or edit-files")]
        permission: String,
        /// When it ends, in Unix milliseconds; none keeps it until it is taken back.
        #[param("When it ends, in Unix milliseconds; none keeps it until it is taken back.")]
        until: Option<u64>,
    },
    /// Hand the workspace in front to a member, who becomes its owner.
    #[effect(kind = "outside")]
    #[effect(label = "session-access-transfer-ownership")]
    TransferOwnership {
        /// The member, by their person id in the list.
        #[param("The member, by their person id in the list.")]
        person: String,
    },
    /// Open the workspace's activity, where its history shows what was done in it.
    #[effect(own_device, kind = "read")]
    #[effect(label = "session-access-review-activity")]
    ReviewActivity,
}

/// The workspace's grants, as the session publishes them: its declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "workspace.access", label = "Access", effects = AccessEffect)]
pub struct AccessRoot;

/// The mount's record index moving: a file or folder renamed, moved or made, so the host path a
/// grant's node stands at is read again. The device's daemon tells every write it takes
/// ([`DaemonWritesFeed`]), and a write to a workspace's files tree is the tree moving.
#[derive(Clone, Default)]
pub(crate) struct MountMoves(Arc<AtomicU64>);

impl MountMoves {
    /// Follow `feed` on `runtime` from now on, `wake` called each time a workspace's files tree is
    /// written, so the reading is read again then.
    pub(crate) fn follow(
        feed: &DaemonWritesFeed,
        runtime: &tokio::runtime::Handle,
        wake: tilo_service::Wake,
    ) -> Self {
        let moves = Self::default();
        let counted = Arc::clone(&moves.0);
        let mut written = feed.follow();
        runtime.spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match written.recv().await {
                    Ok(write) => {
                        // A daemon that missed writes says so with an empty one: every path is
                        // read again, as the mounts may have moved with any of them.
                        if write.workspace.is_empty() || write.app == fs_protocol::tree::FILES_APP {
                            counted.fetch_add(1, Ordering::AcqRel);
                            wake();
                        }
                    }
                    // A write missed is in the tree: every path is read again.
                    Err(RecvError::Lagged(_)) => {
                        counted.fetch_add(1, Ordering::AcqRel);
                        wake();
                    }
                    Err(RecvError::Closed) => return,
                }
            }
        });
        moves
    }

    /// How often a workspace's files tree moved.
    fn revision(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
}

/// What the reading is made from besides the person's own request: the workspaces' governance as
/// the daemon published it, the device's record of chosen files, the mounts' record index and what
/// the device's packages declare their code can reach outside. Each moves only when it changed, so
/// the reading is read again when one of them did and never on a clock.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Inputs {
    tree: u64,
    chosen: u64,
    mounts: u64,
    /// The records the worker found: a grant on one names its file once it was read.
    paths: u64,
    outside: u64,
    emoji: u64,
}

/// The outside capabilities each app's package on this device declares, by app, as the surfaces
/// this process registered (`smtp.send`): what the app's page lists and what a toggle writes.
pub(crate) type DeclaredOutside = dyn Fn() -> Vec<(String, Vec<String>)>;

/// The outside capabilities the packages this device carries declare, by app, each app's sorted.
#[must_use]
pub(crate) fn declared_outside() -> Vec<(String, Vec<String>)> {
    let mut apps: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for (app, surface) in collab_types::app_surface::Surfaces::process().resources() {
        for verb in &surface.verbs {
            apps.entry(app.clone())
                .or_default()
                .extend(verb.outside.iter().cloned());
        }
    }
    apps.into_iter()
        .map(|(app, capabilities)| (app, capabilities.into_iter().collect()))
        .collect()
}

/// The workspace's grants, published as `workspace/access`.
pub(crate) struct Served {
    handle: DesktopHandle,
    /// The person at this desktop: whose own grants read as "you", and who revokes as themselves.
    person: String,
    /// The person's workspaces as the device's daemon publishes them: where a grant taken back is
    /// written, through the same governance a chosen file's grant is written through.
    view: Option<Arc<WorkspaceView>>,
    /// The files people chose for apps outside any workspace: the device's own record.
    chosen: Option<Arc<ChosenTable>>,
    /// The outside capabilities the device's app packages declare, as the app's page lists them.
    outside: std::rc::Rc<DeclaredOutside>,
    /// The mounts' record index, as the device's daemon tells each write it takes.
    mounts: MountMoves,
    /// What the last published reading was read from.
    read_from: RefCell<Option<Inputs>>,
    /// The reading last published.
    last: RefCell<Option<Value>>,
    /// The host path each record was last found at, and the mounts' revision it was read at.
    paths: RefCell<Paths>,
    /// The device's daemon, where the workspace's emoji are read and their actions run; `None`
    /// where a host keeps no daemon of its own (a test).
    daemon: Option<DaemonShell>,
    /// Wakes the loop when the emoji moved.
    wake: tilo_service::Wake,
    /// The emoji record followed for the workspace and person in front.
    emoji: RefCell<Option<EmojiOpen>>,
    /// What a page asked the session to open: the workspace's activity, as the shell's own Review
    /// activity opens it.
    asks: Rc<RefCell<Vec<DesktopAsk>>>,
}

/// The workspace's emoji, followed as the person at this desktop: the record, and the workspace
/// and policy it was followed for.
struct EmojiOpen {
    workspace: String,
    person: String,
    policy: tilo_action_policy::WorkspacePolicy,
    record: FollowedResource<EmojiRecord>,
}

/// A record's place as a worker read it: the mounts' revision it was read at, the record, and
/// where it stands on the host with its path in the workspace's tree, when the mounts hold it.
type Found = (u64, [u8; 16], Option<(PathBuf, String)>);

/// The host paths, and the workspace tree paths, record ids were read as, at the mounts'
/// revision they were read at. The record index is a read of the mount, which waits on the disk
/// and on the file system's daemon: a worker of its own reads it, and the reading is made again
/// once it answered ([`Self::revision`]).
#[cfg_attr(test, derive(Default))]
struct Paths {
    at: Option<u64>,
    resolved: std::collections::HashMap<[u8; 16], (PathBuf, String)>,
    /// The records asked of the worker at these mounts and not answered yet.
    asked: std::collections::HashSet<[u8; 16]>,
    /// Where records are asked for; `None` where no worker reads them (a test's, or one that
    /// could not start, which the error said): nothing is found there.
    asks: Option<std::sync::mpsc::Sender<(u64, [u8; 16])>>,
    /// What the worker found, not taken in yet.
    found: Arc<Mutex<Vec<Found>>>,
    /// How many records the worker found: a reading made before one landed is made again.
    landed: Arc<AtomicU64>,
}

impl Paths {
    /// Records read on a worker of their own, which wakes the loop with `wake` once it found one.
    fn new(wake: tilo_service::Wake) -> Self {
        let found: Arc<Mutex<Vec<Found>>> = Arc::default();
        let landed: Arc<AtomicU64> = Arc::default();
        let (asks, asked) = std::sync::mpsc::channel::<(u64, [u8; 16])>();
        let (finding, landing) = (Arc::clone(&found), Arc::clone(&landed));
        let started = std::thread::Builder::new()
            .name("access-records".into())
            .spawn(move || {
                while let Ok((mounts, record)) = asked.recv() {
                    let node = tilo_app_launch::downloaded::workspace_node(record);
                    let is_found = node.is_some();
                    finding.lock_recover().push((mounts, record, node));
                    // A record the mounts do not hold makes no reading again: it is asked for
                    // again when the reading is made for anything else.
                    if is_found {
                        landing.fetch_add(1, Ordering::AcqRel);
                        wake();
                    }
                }
            });
        let asks = match started {
            Ok(_) => Some(asks),
            Err(error) => {
                tracing::error!(%error, "the files grants name are not found: the worker that reads the record index did not start");
                None
            }
        };
        Self {
            at: None,
            resolved: std::collections::HashMap::new(),
            asked: std::collections::HashSet::new(),
            asks,
            found,
            landed,
        }
    }

    /// How many records the worker found so far: an input of the reading.
    fn revision(&self) -> u64 {
        self.landed.load(Ordering::Acquire)
    }

    /// The record `record` as the mounts at `mounts` say: where it stands on the host, and its
    /// path in the workspace's tree, once the worker read it from the record index. Read again
    /// when the mounts moved since. A record not read yet is asked for and is no path now; one the
    /// mounts do not hold yet — a mount that is not up — is no path kept, so it is looked for
    /// again the next time the reading is made.
    fn node(&mut self, mounts: u64, record: [u8; 16]) -> Option<&(PathBuf, String)> {
        if self.at != Some(mounts) {
            self.resolved.clear();
            self.asked.clear();
            self.at = Some(mounts);
        }
        let landed = std::mem::take(&mut *self.found.lock_recover());
        for (at, found, node) in landed {
            if at != mounts {
                continue;
            }
            self.asked.remove(&found);
            if let Some(node) = node {
                self.resolved.insert(found, node);
            }
        }
        if !self.resolved.contains_key(&record)
            && self.asked.insert(record)
            && let Some(asks) = &self.asks
        {
            let _ = asks.send((mounts, record));
        }
        self.resolved.get(&record)
    }

    /// The host path of `record` as the mounts at `mounts` say: what a caller reaching the file
    /// asks for.
    fn of(&mut self, mounts: u64, record: [u8; 16]) -> Option<&PathBuf> {
        self.node(mounts, record).map(|(host, _)| host)
    }

    /// The workspace's own path of `record`: the one address the tree's views name the node by.
    fn tree_path(&mut self, mounts: u64, record: [u8; 16]) -> Option<&str> {
        self.node(mounts, record).map(|(_, tree)| tree.as_str())
    }
}

impl Served {
    /// The grants of the workspaces `handle` holds, read for `person`.
    pub(crate) fn new(
        handle: DesktopHandle,
        person: String,
        view: Option<Arc<WorkspaceView>>,
        chosen: Option<Arc<ChosenTable>>,
        outside: std::rc::Rc<DeclaredOutside>,
        mounts: MountMoves,
        daemon: Option<DaemonShell>,
        wake: tilo_service::Wake,
    ) -> Self {
        Self {
            handle,
            person,
            view,
            chosen,
            outside,
            mounts,
            read_from: RefCell::new(None),
            last: RefCell::new(None),
            paths: RefCell::new(Paths::new(Arc::clone(&wake))),
            daemon,
            wake,
            emoji: RefCell::new(None),
            asks: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// What a page's asks reach: the session, so Review activity opens the workspace's activity
    /// there as the shell's own does. A host with no asks of its own keeps an empty queue.
    pub(crate) fn with_asks(mut self, asks: Rc<RefCell<Vec<DesktopAsk>>>) -> Self {
        self.asks = asks;
        self
    }

    /// What the reading is made from now: the workspaces' governance, the device's chosen files
    /// and the mounts' record index.
    fn inputs(&self) -> Inputs {
        Inputs {
            tree: self.handle.revision(),
            chosen: self.chosen.as_ref().map_or(0, |table| table.revision()),
            mounts: self.mounts.revision(),
            paths: self.paths.borrow().revision(),
            // What the packages declare moves only when a surface is named or arrives here: the
            // count of those is read, never the declarations rebuilt and compared each pass.
            outside: collab_types::app_surface::Surfaces::process().registered(),
            emoji: self
                .emoji
                .borrow()
                .as_ref()
                .map_or(0, |open| open.record.revision()),
        }
    }

    /// The reading as the workspaces stand now.
    fn read_now(&self) -> Value {
        let person = &self.person;
        let chosen = self
            .chosen
            .as_ref()
            .map(|table| table.all())
            .unwrap_or_default();
        let mounts = self.mounts.revision();
        let outside = (self.outside)();
        let view = self.view.clone();
        let mut paths = self.paths.borrow_mut();
        let mut reading = self.handle.read(|tree| {
            reading_of_view(
                tree,
                person,
                &chosen,
                &outside,
                &mut paths,
                mounts,
                view.as_deref(),
            )
        });
        let workspace = self.handle.read(|tree| tree.active_workspace().cloned());
        let emoji = self.emoji_reading(workspace.as_ref());
        if let Value::Object(fields) = &mut reading {
            fields.insert("emoji".to_owned(), emoji);
        }
        reading
    }

    /// The workspace's own emoji, as the person at this desktop reads them: each one's name, its
    /// picture, and who added it.
    fn emoji_reading(&self, workspace: Option<&Workspace>) -> Value {
        let Some(workspace) = workspace else {
            return Value::Null;
        };
        let Some(record) = self.emoji_record(workspace) else {
            return Value::Null;
        };
        let read = record.get();
        let me = record.me().clone();
        let rows: Vec<Value> =
            read.names()
                .into_iter()
                .filter_map(|name| {
                    let emoji = read.get(name)?;
                    let mine = emoji.added_by == me;
                    let can_remove =
                        (mine && record.may(
                            tilo_session_core::desktop::workspace_settings::emoji_pane::REMOVE_OWN,
                        )) || record.may(
                            tilo_session_core::desktop::workspace_settings::emoji_pane::REMOVE_ANY,
                        );
                    Some(serde_json::json!({
                        "name": name,
                        "picture": emoji.image.to_base64(),
                        "added_by": emoji.added_by.to_string(),
                        "mine": mine,
                        "can_remove": can_remove,
                    }))
                })
                .collect();
        serde_json::json!({
            "can_add": record.may(
                tilo_session_core::desktop::workspace_settings::emoji_pane::ADD,
            ),
            "emoji": rows,
        })
    }

    /// The workspace's emoji record, followed for the workspace in front and this person.
    fn emoji_record(&self, workspace: &Workspace) -> Option<FollowedResource<EmojiRecord>> {
        let daemon = self.daemon.as_ref()?;
        let workspace_id = workspace.id().to_string();
        let mut held = self.emoji.borrow_mut();
        if let Some(open) = held.as_ref().filter(|open| {
            open.workspace == workspace_id
                && open.person == self.person
                && open.policy == workspace.policy
        }) {
            return Some(open.record.clone());
        }
        let id = collab_types::workspace_document_id(tilo_app::tilo_workspace_emoji::KIND);
        let record = FollowedResource::<EmojiRecord>::follow(
            daemon,
            (&workspace_id, tilo_app::tilo_workspace_emoji::OWNER, &id),
            &self.person,
            Arc::clone(&self.wake),
        );
        *held = Some(EmojiOpen {
            workspace: workspace_id,
            person: self.person.clone(),
            policy: workspace.policy.clone(),
            record: record.clone(),
        });
        Some(record)
    }

    /// Add the picture at `path` as one of the workspace's emoji, shrunk to what an emoji keeps;
    /// `name` names it, or its file's name does.
    fn add_emoji(&self, name: &str, path: &str) -> Result<Started, ApiError> {
        let path = path.strip_prefix("file://").unwrap_or(path);
        let bytes = std::fs::read(path)
            .map_err(|error| ApiError::Failed(format!("the picture could not be read: {error}")))?;
        let small = make_small(&bytes);
        let Small::Ready(png) = small else {
            return Err(ApiError::Failed(
                "the picture is not a PNG or WebP that fits an emoji".to_owned(),
            ));
        };
        let mut tree = self.handle.read(Clone::clone);
        let workspace = tree
            .active_workspace_mut()
            .ok_or_else(|| ApiError::Failed(t("session-workspace-access-no-workspace")))?;
        let record = self.emoji_record(workspace).ok_or_else(|| {
            ApiError::Failed("this desktop reaches no daemon keeping its emoji".to_owned())
        })?;
        let stem = std::path::Path::new(path)
            .file_stem()
            .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
        let name = if name.trim().is_empty() {
            record.get().free_name(&stem).ok_or_else(|| {
                ApiError::Failed("the picture's name cannot name an emoji".to_owned())
            })?
        } else {
            name.trim().to_owned()
        };
        let image = EmojiImage(png).to_base64();
        let invoke = EmojiRecord::ADD_EMOJI.with(emoji_actions::AddEmoji {
            name: name.clone(),
            image,
        });
        Ok(answered_by_the_write(
            &record,
            &invoke,
            serde_json::json!({ "emoji": name }),
        ))
    }

    /// Remove the workspace's emoji `name`, as the person at this desktop: their own, or anyone's
    /// as a moderator.
    fn remove_emoji(&self, name: &str) -> Result<Started, ApiError> {
        let mut tree = self.handle.read(Clone::clone);
        let workspace = tree
            .active_workspace_mut()
            .ok_or_else(|| ApiError::Failed(t("session-workspace-access-no-workspace")))?;
        let record = self.emoji_record(workspace).ok_or_else(|| {
            ApiError::Failed("this desktop reaches no daemon keeping its emoji".to_owned())
        })?;
        let Some(emoji) = record.get().get(name).cloned() else {
            return Err(ApiError::Failed(format!("there is no emoji :{name}:")));
        };
        let invoke = if emoji.added_by == *record.me()
            && record.may(tilo_session_core::desktop::workspace_settings::emoji_pane::REMOVE_OWN)
        {
            EmojiRecord::REMOVE_EMOJI.with(emoji_actions::RemoveEmoji {
                name: name.to_owned(),
            })
        } else if record.may(tilo_session_core::desktop::workspace_settings::emoji_pane::REMOVE_ANY)
        {
            EmojiRecord::REMOVE_ANY_EMOJI.with(emoji_actions::RemoveAnyEmoji {
                name: name.to_owned(),
            })
        } else {
            return Err(ApiError::Failed(
                "the workspace does not let this person remove that emoji".to_owned(),
            ));
        };
        Ok(answered_by_the_write(
            &record,
            &invoke,
            serde_json::json!({ "removed": name }),
        ))
    }

    /// The reading, read again when what it is made from moved since it was last read.
    fn current(&self) -> Value {
        if let (Some(read_from), Some(reading)) = (
            self.read_from.borrow().as_ref(),
            self.last.borrow().as_ref(),
        ) && *read_from == self.inputs()
        {
            return reading.clone();
        }
        self.reread()
    }

    /// Read the reading now, hold it, and answer it.
    fn reread(&self) -> Value {
        let inputs = self.inputs();
        let reading = self.read_now();
        *self.read_from.borrow_mut() = Some(inputs);
        *self.last.borrow_mut() = Some(reading.clone());
        reading
    }

    /// The action that takes the grant or the choice `id` back.
    fn revoke(&self, id: &str) -> Result<Started, ApiError> {
        let id = id.to_owned();
        if let Some((workspace, app, token)) = chosen_id(&id) {
            let table = self
                .chosen
                .as_ref()
                .ok_or_else(|| ApiError::Failed(t("session-access-no-records")))?;
            let key = AppKey::new(&workspace, &app)
                .ok_or_else(|| ApiError::Failed(t("session-access-no-records")))?;
            if !table.forget(&key, &token) {
                return Err(ApiError::Failed(t("session-access-already-gone")));
            }
            return Ok(Started::Done(output(&id)));
        }
        // A workspace's grant: the change is the workspace's, written through the governance it
        // admits like any other, as the person at this desktop.
        let Some(workspace) = self.find_grant(&id) else {
            return Err(ApiError::Failed(t("session-access-already-gone")));
        };
        let mut tree = self.handle.read(Clone::clone);
        let Some(held) = tree
            .workspaces
            .iter_mut()
            .find(|held| held.id().to_string() == workspace)
        else {
            return Err(ApiError::Failed(t("session-access-already-gone")));
        };
        // What the workspace's own policy says of the person taking it back: the same check the
        // sheet and the workspace's host make.
        let edit = apply_revoke(held, &self.person, &id)
            .map_err(|refusal| ApiError::Failed(refusal.to_string()))?;
        if edit.is_empty() {
            return Err(ApiError::Failed(t("session-access-already-gone")));
        }
        let view = self.view.clone();
        let written = view
            .as_ref()
            .map(|view| crate::membership::Membership::of(&**view, held.id()).changes(held, &edit));
        let workspace_id = held.id();
        Ok(self.write(tree, workspace_id, view, written, output(&id)))
    }

    /// Let `app` carry out `capability` in `workspace`, or stop it: the denial is a grant of the
    /// workspace's, written through the governance a chosen file's grant is written through, as
    /// the person at this desktop, and taking it back revokes that same grant.
    fn set_outside(
        &self,
        workspace: &str,
        app: &str,
        capability: &str,
        allowed: bool,
    ) -> Result<Started, ApiError> {
        // Only a capability its package declares is the app's to reach: the page lists what is
        // declared, and a change naming another would write a grant nothing reads.
        if !(self.outside)().iter().any(|(declared_app, capabilities)| {
            declared_app == app && capabilities.iter().any(|declared| declared == capability)
        }) {
            return Err(ApiError::InvalidArguments(format!(
                "{app} declares no outside capability `{capability}`"
            )));
        }
        let mut tree = self.handle.read(Clone::clone);
        let Some(held) = tree
            .workspaces
            .iter_mut()
            .find(|held| held.id().to_string() == workspace)
        else {
            return Err(ApiError::Failed(t("session-access-already-gone")));
        };
        let id = tilo_action_policy::roles::outside_capability_grant_id(app, capability);
        let now = tilo_clock::unix_now();
        let edit = if allowed {
            // Nothing to hand back: the app's declared capability already goes.
            if held.policy.grants.iter().all(|held| held.id != id) {
                return Ok(Started::Done(outside_output(id.as_str())));
            }
            held.policy
                .change_all_as_at(
                    &self.person,
                    vec![tilo_action_policy::Change::Revoke(id.clone())],
                    now,
                )
                .map_err(|refusal| ApiError::Failed(refusal.to_string()))?
        } else {
            let denial = tilo_action_policy::roles::outside_capability_denial(
                workspace,
                app,
                capability,
                Grantee::person(self.person.clone()),
            );
            held.policy
                .change_all_as_at(
                    &self.person,
                    vec![tilo_action_policy::Change::Grant(denial)],
                    now,
                )
                .map_err(|refusal| ApiError::Failed(refusal.to_string()))?
        };
        let view = self.view.clone();
        let written = view
            .as_ref()
            .map(|view| crate::membership::Membership::of(&**view, held.id()).changes(held, &edit));
        let workspace_id = held.id();
        Ok(self.write(
            tree,
            workspace_id,
            view,
            written,
            outside_output(id.as_str()),
        ))
    }

    /// Let `app` drive `device` in `workspace` for `kinds` of action, or take that back: the
    /// workspace's own app-grant action, asked of the daemon keeping it, which decides and
    /// records the change as any grant. The session keeps no grant of its own.
    fn set_drive(
        &self,
        workspace: &str,
        app: &str,
        device: &str,
        kinds: &str,
        allowed: bool,
    ) -> Result<Started, ApiError> {
        if workspace.is_empty() || app.is_empty() {
            return Err(ApiError::InvalidArguments(
                "a workspace and an app name which grant to set".to_owned(),
            ));
        }
        let device = hex::decode(device)
            .map_err(|error| {
                ApiError::InvalidArguments(format!("`{device}` is no device key: {error}"))
            })
            .and_then(|key| {
                <[u8; 32]>::try_from(key).map_err(|key| {
                    ApiError::InvalidArguments(format!(
                        "a device key is 32 bytes, not {}",
                        key.len()
                    ))
                })
            })?;
        if !matches!(kinds, "read" | "all") {
            return Err(ApiError::InvalidArguments(format!(
                "`{kinds}` is neither read nor all"
            )));
        }
        let view = self.view.clone().ok_or_else(|| {
            ApiError::Failed(
                "this desktop reaches no daemon keeping the workspace, so it cannot set the grant"
                    .to_owned(),
            )
        })?;
        let workspace_id = tilo_desktop_model::WorkspaceId::parse(workspace)
            .ok_or_else(|| ApiError::InvalidArguments(format!("`{workspace}` is no workspace")))?;
        let arguments = Map::from_iter([
            ("app".to_owned(), Value::String(app.to_owned())),
            ("device".to_owned(), Value::String(hex::encode(device))),
            ("kinds".to_owned(), Value::String(kinds.to_owned())),
            ("allowed".to_owned(), Value::Bool(allowed)),
        ]);
        let answer = view.ask_in(
            workspace_id,
            tilo_actions::remote::RemoteActionTarget::workspace_governance(
                workspace,
                tilo_actions::remote::WORKSPACE_APP_GRANT,
            ),
            arguments,
        );
        Ok(Started::Later(crate::landing::off_loop(async move {
            let answer = answer
                .await
                .map_err(|failure| ApiError::Failed(failure.message))?;
            Ok(tilo_actions::ActionOutput {
                value: Some(answer),
                resources: Vec::new(),
            })
        })))
    }

    /// Give `person` the role `role` in the workspace in front: the workspace's own rule decides,
    /// so a change the person may not make is refused whatever the page offered.
    fn set_role(&self, person: &str, role: &str) -> Result<Started, ApiError> {
        let Some(role) = tilo_action_policy::Role::parse(role) else {
            return Err(ApiError::InvalidArguments(format!(
                "`{role}` is no role a workspace hands out"
            )));
        };
        let person = person.to_owned();
        let answer = serde_json::json!({ "role": person });
        self.change_in_front(
            move |workspace, actor| {
                tilo_session_core::desktop::workspace_settings::set_member_role(
                    workspace, actor, &person, role,
                )
            },
            answer,
        )
    }

    /// Remove `person` from the workspace in front.
    fn remove_member(&self, person: &str) -> Result<Started, ApiError> {
        let person = person.to_owned();
        let answer = serde_json::json!({ "removed": person });
        self.change_in_front(
            move |workspace, actor| {
                tilo_session_core::desktop::workspace_settings::remove_member(
                    workspace, actor, &person,
                )
            },
            answer,
        )
    }

    /// Give `subject` the permission `permission` in the workspace in front, for as long as
    /// `until` says: the same grant a chooser writes, checked by the workspace's governance as
    /// the person at this desktop. A subject the workspace does not hold, or an end already
    /// past, makes no change.
    fn grant(
        &self,
        subject: &str,
        permission: &str,
        until: Option<u64>,
    ) -> Result<Started, ApiError> {
        let (subject, permission) = (subject.to_owned(), permission.to_owned());
        let answer = serde_json::json!({
            "granted": subject,
            "permission": permission,
        });
        self.change_in_front(
            move |workspace, actor| {
                use tilo_session_core::desktop::workspace_settings as domain;
                let now = tilo_clock::unix_now_ms();
                let Some(draft) = domain::draft_for(workspace, &subject, &permission, until, now)
                else {
                    return Ok(domain::PolicyEdit::default());
                };
                domain::apply_grant_draft(workspace, actor, &draft)
            },
            answer,
        )
    }

    /// Hand the workspace in front to `person`, who becomes its owner: the workspace's own rule
    /// decides, and refuses it from anyone but its owner.
    fn transfer_ownership(&self, person: &str) -> Result<Started, ApiError> {
        let person = person.to_owned();
        let answer = serde_json::json!({ "owner": person });
        self.change_in_front(
            move |workspace, actor| {
                tilo_session_core::desktop::workspace_settings::transfer_ownership(
                    workspace, actor, &person,
                )
            },
            answer,
        )
    }

    /// Ask the session to open the workspace's activity, where its history shows what was done
    /// in it: the same view the shell's own Review activity opens.
    fn review_activity(&self) -> Started {
        self.asks
            .borrow_mut()
            .push(DesktopAsk::Intent(ChromeIntent::ShowActivity));
        Started::Done(tilo_actions::ActionOutput::default())
    }

    /// Have the next app open `resource` for everyone in the workspace in front.
    fn next_default(&self, resource: &str) -> Result<Started, ApiError> {
        let Some(kind) = desktop_policy::ResourceKind::parse(resource) else {
            return Err(ApiError::InvalidArguments(format!(
                "`{resource}` is no kind of file or link"
            )));
        };
        let candidates = crate::app_icons::app_lists()
            .unwrap_or_default()
            .candidates
            .clone();
        let resolver = desktop_policy::DefaultAppResolver::new(&candidates);
        let mut tree = self.handle.read(Clone::clone);
        let person = self.person.clone();
        let Some(workspace) = tree.active_workspace_mut() else {
            return Err(ApiError::Failed(t("session-workspace-access-no-workspace")));
        };
        let next = tilo_session_core::desktop::workspace_settings::next_workspace_default(
            workspace.default_apps.policy.get(&kind),
            &kind,
            &candidates,
        );
        if workspace.default_apps.policy.get(&kind) != Some(&next) {
            let answer = kind.as_str().to_owned();
            workspace
                .set_default_app_policy_as(&person, kind, next, &resolver)
                .map_err(|error| ApiError::Failed(error.to_string()))?;
            self.handle.replace_tree(tree);
            return Ok(Started::Done(tilo_actions::ActionOutput {
                value: Some(serde_json::json!({ "default": answer })),
                resources: Vec::new(),
            }));
        }
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    /// Have the next app open `resource` for this person, in the workspace in front.
    fn next_personal_default(&self, resource: &str) -> Result<Started, ApiError> {
        let Some(kind) = desktop_policy::ResourceKind::parse(resource) else {
            return Err(ApiError::InvalidArguments(format!(
                "`{resource}` is no kind of file or link"
            )));
        };
        let candidates = crate::app_icons::app_lists()
            .unwrap_or_default()
            .candidates
            .clone();
        let resolver = desktop_policy::DefaultAppResolver::new(&candidates);
        let mut tree = self.handle.read(Clone::clone);
        let person = self.person.clone();
        let Some(workspace) = tree.active_workspace_mut() else {
            return Err(ApiError::Failed(t("session-workspace-access-no-workspace")));
        };
        let current = workspace
            .default_apps
            .user_choices
            .get(&person)
            .and_then(|choices| choices.get(&kind))
            .cloned();
        let next = tilo_session_core::desktop::workspace_settings::next_user_default(
            current.as_ref(),
            &kind,
            &candidates,
        );
        if current.as_ref() != Some(&next) {
            let answer = kind.as_str().to_owned();
            workspace
                .set_default_app_choice_as(&person, &person, kind, next, &resolver)
                .map_err(|error| ApiError::Failed(error.to_string()))?;
            self.handle.replace_tree(tree);
            return Ok(Started::Done(tilo_actions::ActionOutput {
                value: Some(serde_json::json!({ "default": answer })),
                resources: Vec::new(),
            }));
        }
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    /// Create a workspace-defined role, or rename one, as the person at this desktop.
    fn define_role(&self, role: &str, name: &str) -> Result<Started, ApiError> {
        let name = name.trim().to_owned();
        if name.is_empty() || name.len() > 64 {
            return Err(ApiError::InvalidArguments(
                "a role is called by 1 to 64 characters".to_owned(),
            ));
        }
        let id = if role.trim().is_empty() {
            uuid::Uuid::new_v4().simple().to_string()
        } else {
            role.trim().to_owned()
        };
        let answer = serde_json::json!({ "role": id });
        self.change_in_front(
            move |workspace, actor| {
                workspace.policy.change_all_as_at(
                    actor,
                    vec![tilo_action_policy::Change::DefineRole {
                        id: id.clone(),
                        name: name.clone(),
                    }],
                    tilo_clock::unix_now(),
                )
            },
            answer,
        )
    }

    /// Give `person` the workspace-defined `role`, or take it back.
    fn set_custom_role(
        &self,
        person: &str,
        role: &str,
        assigned: bool,
    ) -> Result<Started, ApiError> {
        let person = person.to_owned();
        let role = role.to_owned();
        let answer = serde_json::json!({ "person": person, "role": role });
        self.change_in_front(
            move |workspace, actor| {
                workspace.policy.change_all_as_at(
                    actor,
                    vec![tilo_action_policy::Change::SetMemberCustomRole {
                        person: person.clone(),
                        role: role.clone(),
                        assigned,
                    }],
                    tilo_clock::unix_now(),
                )
            },
            answer,
        )
    }

    /// Remove a workspace-defined role and its rules.
    fn remove_custom_role(&self, role: &str) -> Result<Started, ApiError> {
        let role = role.to_owned();
        let answer = serde_json::json!({ "removed": role });
        self.change_in_front(
            move |workspace, actor| {
                workspace.policy.change_all_as_at(
                    actor,
                    vec![tilo_action_policy::Change::RemoveRole { id: role.clone() }],
                    tilo_clock::unix_now(),
                )
            },
            answer,
        )
    }

    /// Set who may read or change a document, its app's documents, or the workspace's.
    fn set_document_access(
        &self,
        who: &str,
        app: &str,
        document: &str,
        access: &str,
    ) -> Result<Started, ApiError> {
        if who.is_empty() || access.is_empty() {
            return Err(ApiError::InvalidArguments(
                "an access rule names who and what it allows".to_owned(),
            ));
        }
        let (who, app, document, access) = (
            who.to_owned(),
            app.to_owned(),
            document.to_owned(),
            access.to_owned(),
        );
        let answer = serde_json::json!({ "who": who, "app": app, "document": document });
        self.change_in_front(
            move |workspace, actor| {
                tilo_session_core::desktop::workspace_settings::set_document_access(
                    workspace,
                    actor,
                    (&who, &app, &document),
                    &access,
                )
            },
            answer,
        )
    }

    /// Answer what `agent` may do of `kind` in `app`, or (`answer` empty) follow its admission
    /// there again.
    fn set_agent_answer(
        &self,
        agent: &str,
        person: &str,
        app: &str,
        kind: &str,
        answer: &str,
    ) -> Result<Started, ApiError> {
        use tilo_action_policy::agent_answers::AnswerScope;
        let Some(kind) =
            tilo_session_core::desktop::workspace_settings::agent_access::kind_from_key(kind)
        else {
            return Err(ApiError::InvalidArguments(
                "an answer is for reading, changes or outside effects".to_owned(),
            ));
        };
        let answer = if answer.trim().is_empty() {
            None
        } else {
            Some(
                tilo_action_policy::Answer::parse(answer.trim()).ok_or_else(|| {
                    ApiError::InvalidArguments("an answer is allow, ask or deny".to_owned())
                })?,
            )
        };
        let (agent, person, app) = (agent.to_owned(), person.to_owned(), app.to_owned());
        let reply = serde_json::json!({
            "agent": agent,
            "person": person,
            "app": app,
            "answer": answer.map(|answer| answer.to_string()).unwrap_or_default(),
        });
        self.change_in_front(
            move |workspace, writer| {
                Ok(
                    tilo_session_core::desktop::workspace_settings::agent_access::answers_set(
                        workspace,
                        (&agent, &person),
                        writer,
                        &[(AnswerScope::app(&app), kind, answer)],
                    ),
                )
            },
            reply,
        )
    }

    /// Stop always allowing `agent` the action `action` of `app`, so it asks the person first
    /// again: the answers the workspace keeps for that action at any of its resources go, and
    /// the admission and the broader answers decide there again.
    fn reset_agent_exception(
        &self,
        agent: &str,
        person: &str,
        app: &str,
        kind: &str,
        action: &str,
    ) -> Result<Started, ApiError> {
        use tilo_action_policy::Grantee;
        use tilo_action_policy::agent_answers::AnswerScope;
        use tilo_session_core::desktop::workspace_settings::agent_access::kind_from_key;
        let Some(kind_of_action) = kind_from_key(kind) else {
            return Err(ApiError::InvalidArguments(
                "an answer is for reading, changes or outside effects".to_owned(),
            ));
        };
        let (agent, person, app, action) = (
            agent.to_owned(),
            person.to_owned(),
            app.to_owned(),
            action.to_owned(),
        );
        let reply = serde_json::json!({
            "agent": agent,
            "person": person,
            "app": app,
            "kind": kind,
            "action": action,
        });
        self.change_in_front(
            move |workspace, writer| {
                let mut answers = Vec::new();
                for grant in &workspace.policy.grants {
                    if !tilo_action_policy::agent_answers::is_answer(grant)
                        || grant.grantee != Grantee::agent(&agent, &person)
                        || !grant.kinds.contains(kind_of_action)
                    {
                        continue;
                    }
                    let Some(scope) = AnswerScope::of_node(&grant.node) else {
                        continue;
                    };
                    let AnswerScope::Action {
                        app: named,
                        action: named_action,
                        ..
                    } = &scope
                    else {
                        continue;
                    };
                    if named == &app && named_action == &action {
                        answers.push((scope.clone(), kind_of_action, None));
                    }
                }
                Ok(
                    tilo_session_core::desktop::workspace_settings::agent_access::answers_set(
                        workspace,
                        (&agent, &person),
                        writer,
                        &answers,
                    ),
                )
            },
            reply,
        )
    }

    /// Let the agent the grant `id` names use its device, or keep it off: the same grant, given
    /// again by the person at this desktop with the other answer. A denial is never taken away,
    /// for a device lets its person's agent on when it finds no answer for it.
    fn set_agent_device(&self, id: &str, allowed: bool) -> Result<Started, ApiError> {
        let Some((agent, person, device)) = tilo_action_policy::roles::agent_device_of(id) else {
            return Err(ApiError::InvalidArguments(format!(
                "`{id}` names no agent's grant on a device"
            )));
        };
        let held = self.handle.read(|tree| {
            tree.active_workspace().is_some_and(|workspace| {
                workspace
                    .policy
                    .grants
                    .iter()
                    .any(|grant| grant.id.as_str() == id)
            })
        });
        if !held {
            return Err(ApiError::Failed(t("session-access-already-gone")));
        }
        let answer = if allowed {
            tilo_action_policy::Answer::Allow
        } else {
            tilo_action_policy::Answer::Deny
        };
        let (id, agent, person) = (id.to_owned(), agent.to_owned(), person.to_owned());
        let reply = serde_json::json!({ "id": id, "allowed": allowed });
        self.change_in_front(
            move |workspace, writer| {
                let grant = tilo_action_policy::roles::agent_device_grant(
                    &workspace.policy.workspace,
                    (&agent, &person),
                    &device,
                    answer,
                    writer,
                );
                let mut edit =
                    tilo_session_core::desktop::workspace_settings::PolicyEdit::default();
                if !workspace.policy.grants.contains(&grant) {
                    // The answer replaces whatever the workspace said of the agent on the device,
                    // under the id it has now or the one a device wrote it under before.
                    edit.revoked = workspace.policy.revoke_grants_matching(|held| {
                        tilo_action_policy::roles::agent_device_of(held.id.as_str())
                            == Some((agent.as_str(), person.as_str(), device))
                            && held.id != grant.id
                    });
                    workspace.policy.grants.retain(|held| held.id != grant.id);
                    edit.granted.push(grant.id.clone());
                    workspace.policy.grants.push(grant);
                }
                Ok(edit)
            },
            reply,
        )
    }

    /// Return an agent's answers in `app` to its admission's.
    fn reset_agent_answers(
        &self,
        agent: &str,
        person: &str,
        app: &str,
    ) -> Result<Started, ApiError> {
        use tilo_action_policy::agent_answers::AnswerScope;
        use tilo_session_core::desktop::workspace_settings::agent_access::KINDS;
        let (agent, person, app) = (agent.to_owned(), person.to_owned(), app.to_owned());
        let reply = serde_json::json!({ "agent": agent, "person": person, "app": app });
        self.change_in_front(
            move |workspace, writer| {
                let scope = AnswerScope::app(&app);
                let answers: Vec<_> = KINDS
                    .iter()
                    .map(|kind| (scope.clone(), *kind, None))
                    .collect();
                Ok(
                    tilo_session_core::desktop::workspace_settings::agent_access::answers_set(
                        workspace,
                        (&agent, &person),
                        writer,
                        &answers,
                    ),
                )
            },
            reply,
        )
    }

    /// Apply `change` to the workspace in front, as the person at this desktop, and write what it
    /// changed through the workspace's governance: what a role change and a removal answer.
    fn change_in_front(
        &self,
        change: impl Fn(
            &mut Workspace,
            &str,
        ) -> Result<
            tilo_session_core::desktop::workspace_settings::PolicyEdit,
            tilo_action_policy::Refusal,
        >,
        answer: Value,
    ) -> Result<Started, ApiError> {
        let mut tree = self.handle.read(Clone::clone);
        let person = self.person.clone();
        let Some(workspace) = tree.active_workspace_mut() else {
            return Err(ApiError::Failed(t("session-workspace-access-no-workspace")));
        };
        let edit =
            change(workspace, &person).map_err(|refusal| ApiError::Failed(refusal.to_string()))?;
        let workspace_id = workspace.id();
        let view = self.view.clone();
        let written = view.as_ref().map(|view| {
            crate::membership::Membership::of(&**view, workspace_id).changes(workspace, &edit)
        });
        Ok(self.write(
            tree,
            workspace_id,
            view,
            written,
            tilo_actions::ActionOutput {
                value: Some(answer),
                resources: Vec::new(),
            },
        ))
    }

    /// Write what `edit` changed in `workspace` through `view`'s governance, or keep it here when
    /// this session holds none: what a revoke and an outside capability's toggle both answer.
    fn write(
        &self,
        tree: tilo_desktop_model::Layout,
        workspace: tilo_desktop_model::WorkspaceId,
        view: Option<Arc<WorkspaceView>>,
        written: Option<Vec<tilo_peer_state::workspace_membership::WorkspaceMembershipCommand>>,
        answer: tilo_actions::ActionOutput,
    ) -> Started {
        let Some(view) = view else {
            // A session that holds no workspace's governance has only the shell: the change
            // stands here, and nowhere else.
            self.handle.replace_tree(tree);
            return Started::Done(answer);
        };
        let written = written.unwrap_or_default();
        Started::Later(crate::landing::off_loop(async move {
            crate::membership::Membership::of(&*view, workspace)
                .write(&written)
                .await
                .map_err(ApiError::Failed)?;
            Ok(answer)
        }))
    }

    /// The workspace holding a grant or a capability with `id`, as the shell reads it.
    fn find_grant(&self, id: &str) -> Option<String> {
        self.handle.read(|tree| {
            tree.workspaces
                .iter()
                .find(|workspace| {
                    workspace
                        .policy
                        .grants
                        .iter()
                        .any(|grant| grant.id.as_str() == id)
                        || workspace.sandbox.iter().any(|cap| cap.id == id)
                })
                .map(|workspace| workspace.id().to_string())
        })
    }
}

impl Service for Served {
    fn poll(&mut self) -> bool {
        let inputs = self.inputs();
        if self.read_from.borrow().as_ref() == Some(&inputs) {
            return false;
        }
        let reading = self.read_now();
        *self.read_from.borrow_mut() = Some(inputs);
        let changed = self.last.borrow().as_ref() != Some(&reading);
        *self.last.borrow_mut() = Some(reading);
        changed
    }

    /// The instant a grant this reading shows stops standing: a lifetime that ends, or the
    /// person's own restriction, which says whether they may take one back.
    fn wakes_in(&self) -> Option<Duration> {
        let now = tilo_clock::unix_now();
        let context = tilo_action_policy::Context::at_secs(now);
        let person = &self.person;
        self.handle.read(|tree| {
            let mut soonest: Option<u64> = None;
            let mut consider = |at: u64| {
                if at > now.saturating_mul(1000) && soonest.is_none_or(|held| at < held) {
                    soonest = Some(at);
                }
            };
            for workspace in &tree.workspaces {
                if let Some(at) = workspace.policy.restricted_until(person, &context) {
                    consider(at);
                }
                for grant in &workspace.policy.grants {
                    if let tilo_action_types::Lifetime::Until(at) = grant.lifetime {
                        consider(at);
                    }
                }
                for capability in &workspace.sandbox {
                    if let tilo_action_types::Lifetime::Until(at) = capability.lifetime {
                        consider(at);
                    }
                }
            }
            soonest.map(|at| Duration::from_millis(at.saturating_sub(now.saturating_mul(1000))))
        })
    }

    fn resources(&self) -> Vec<ResourceSpec> {
        vec![tilo_service::offer::<AccessEffect>(
            tilo_resource::LiveRow::typed::<AccessRoot>(RESOURCE, t("session-workspace-access"))
                .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == RESOURCE).then(|| self.current())
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        match tilo_service::decode::<AccessEffect>(&self.resources(), resource, action, arguments)?
        {
            AccessEffect::Revoke { id } => {
                if id.is_empty() {
                    return Err(ApiError::InvalidArguments(
                        "an id names what to take back".to_owned(),
                    ));
                }
                self.revoke(&id)
            }
            AccessEffect::SetOutside {
                workspace,
                app,
                capability,
                allowed,
            } => {
                if workspace.is_empty() || app.is_empty() || capability.is_empty() {
                    return Err(ApiError::InvalidArguments(
                        "a workspace, an app and a capability name which reach to set".to_owned(),
                    ));
                }
                self.set_outside(&workspace, &app, &capability, allowed)
            }
            AccessEffect::SetDrive {
                workspace,
                app,
                device,
                kinds,
                allowed,
            } => self.set_drive(&workspace, &app, &device, &kinds, allowed),
            AccessEffect::SetRole { person, role } => self.set_role(&person, &role),
            AccessEffect::RemoveMember { person } => self.remove_member(&person),
            AccessEffect::NextDefault { resource } => self.next_default(&resource),
            AccessEffect::NextPersonalDefault { resource } => self.next_personal_default(&resource),
            AccessEffect::DefineRole { role, name } => self.define_role(&role, &name),
            AccessEffect::SetCustomRole {
                person,
                role,
                assigned,
            } => self.set_custom_role(&person, &role, assigned),
            AccessEffect::RemoveCustomRole { role } => self.remove_custom_role(&role),
            AccessEffect::SetDocumentAccess {
                who,
                app,
                document,
                rule,
            } => self.set_document_access(&who, &app, &document, &rule),
            AccessEffect::SetAgentAnswer {
                agent,
                person,
                app,
                kind,
                answer,
            } => self.set_agent_answer(&agent, &person, &app, &kind, &answer),
            AccessEffect::ResetAgentAnswers { agent, person, app } => {
                self.reset_agent_answers(&agent, &person, &app)
            }
            AccessEffect::ResetAgentException {
                agent,
                person,
                app,
                kind,
                action,
            } => self.reset_agent_exception(&agent, &person, &app, &kind, &action),
            AccessEffect::Grant {
                subject,
                permission,
                until,
            } => self.grant(&subject, &permission, until),
            AccessEffect::TransferOwnership { person } => self.transfer_ownership(&person),
            AccessEffect::ReviewActivity => Ok(self.review_activity()),
            AccessEffect::SetAgentDevice { id, allowed } => self.set_agent_device(&id, allowed),
            AccessEffect::AddEmoji { name, path } => self.add_emoji(&name, &path),
            AccessEffect::RemoveEmoji { name } => self.remove_emoji(&name),
        }
    }
}

/// What a revoke answers.
fn output(id: &str) -> tilo_actions::ActionOutput {
    tilo_actions::ActionOutput {
        value: Some(serde_json::json!({ "revoked": id })),
        resources: Vec::new(),
    }
}

/// What a capability's toggle answers.
fn outside_output(id: &str) -> tilo_actions::ActionOutput {
    tilo_actions::ActionOutput {
        value: Some(serde_json::json!({ "outside": id })),
        resources: Vec::new(),
    }
}

/// The workspace, app and token a device-record choice's id names (`chosen:<workspace>:<app>:<token>`).
fn chosen_id(id: &str) -> Option<(String, String, String)> {
    let rest = id.strip_prefix("chosen:")?;
    let (workspace, rest) = rest.split_once(':')?;
    let (app, token) = rest.split_once(':')?;
    (!workspace.is_empty() && !app.is_empty() && !token.is_empty())
        .then(|| (workspace.to_owned(), app.to_owned(), token.to_owned()))
}

/// `invoke` on the workspace's emoji, answered once the daemon says how it went: a refused
/// write reaches whoever asked in the daemon's words, never as done.
fn answered_by_the_write(
    record: &FollowedResource<EmojiRecord>,
    invoke: &tilo_resource::Invoke<EmojiRecord>,
    value: Value,
) -> Started {
    let (went, answer) = tokio::sync::oneshot::channel();
    if let Some(refusal) = invoke.refusal() {
        let _ = went.send(Err(refusal.to_owned()));
    } else {
        record.invoke_unwaited(invoke, move |how| {
            let _ = went.send(how);
        });
    }
    Started::Later(crate::landing::off_loop(async move {
        answer
            .await
            .map_err(|_| "this device's daemon did not answer".to_owned())
            .and_then(|how| how)
            .map_err(ApiError::Failed)?;
        Ok(tilo_actions::ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        })
    }))
}

/// The grants the workspaces of `tree` give, as the Permissions tab lists them, each with the app
/// it is for and the file or folder its node is; the files chosen outside any workspace, in the
/// same list; and each app's outside capabilities, as its page turns them off and on.
#[cfg(test)]
fn reading_of(
    tree: &tilo_desktop_model::Layout,
    person: &str,
    chosen: &[(AppKey, String, tilo_dialogs::chosen::Chosen)],
    outside: &[(String, Vec<String>)],
    paths: &mut Paths,
    mounts: u64,
) -> Value {
    reading_of_view(tree, person, chosen, outside, paths, mounts, None)
}

/// [`reading_of`], with what only a session holding the workspace's own view knows: the documents
/// its apps publish and whether the workspace may be deleted here.
fn reading_of_view(
    tree: &tilo_desktop_model::Layout,
    person: &str,
    chosen: &[(AppKey, String, tilo_dialogs::chosen::Chosen)],
    outside: &[(String, Vec<String>)],
    paths: &mut Paths,
    mounts: u64,
    view: Option<&WorkspaceView>,
) -> Value {
    let apps = crate::workspace_settings::Directory::default();
    let now = tilo_clock::unix_now();
    let mut groups: Vec<(String, String, Vec<Value>)> = Vec::new();
    let mut shares: Vec<Value> = Vec::new();
    for workspace in &tree.workspaces {
        let grants: Vec<Value> = listed_permissions(workspace, &apps, person)
            .into_iter()
            .filter_map(|grant| entry_of(workspace, &apps, person, &grant, now, paths, mounts))
            .collect();
        groups.push((workspace.id().to_string(), workspace.name.clone(), grants));
        shares.extend(
            tilo_workspace_service::workspace_grants::shared_out(
                workspace,
                person,
                now.saturating_mul(1000),
            )
            .into_iter()
            .map(|share| share_of(&share, paths, mounts)),
        );
    }
    // The files people chose outside any workspace: the device's own record, listed in the
    // workspace it was chosen in.
    for (key, token, held) in chosen {
        let entry = chosen_entry(key, token, held);
        match groups.iter_mut().find(|(id, _, _)| id == key.workspace()) {
            Some((_, _, grants)) => grants.push(entry),
            None => groups.push((key.workspace().to_owned(), String::new(), vec![entry])),
        }
    }
    let workspaces: Vec<Value> = groups
        .into_iter()
        .filter(|(_, _, grants)| !grants.is_empty())
        .map(|(id, name, grants)| {
            serde_json::json!({
                "id": id,
                "name": name,
                "grants": grants,
            })
        })
        .collect();
    let outside: Vec<Value> = tree
        .workspaces
        .iter()
        .filter_map(|workspace| outside_of(workspace, person, outside, now))
        .collect();
    let drives: Vec<Value> = tree
        .workspaces
        .iter()
        .flat_map(|workspace| drives_of(workspace, person, now))
        .collect();
    let governance = tree
        .active_workspace()
        .map(|workspace| governance_of(tree, workspace, person, now, view));
    let defaults = tree
        .active_workspace()
        .map(|workspace| defaults_of(workspace, person));
    let documents = tree
        .active_workspace()
        .and_then(|workspace| documents_of(workspace, view));
    let agent_answers = tree.active_workspace().map(agent_answers_of);
    let agent_exceptions = tree.active_workspace().map(agent_exceptions_of);
    let agent_devices = tree.active_workspace().map_or_else(
        || Value::Array(Vec::new()),
        |workspace| agent_devices_of(workspace, person, now),
    );
    serde_json::json!({
        "known": !tree.workspaces.is_empty(),
        "workspaces": workspaces,
        "outside": outside,
        "drives": drives,
        "shares": shares,
        "governance": governance,
        "defaults": defaults,
        "documents": documents,
        "agent_answers": agent_answers,
        "agent_exceptions": agent_exceptions,
        "agent_devices": agent_devices,
    })
}

/// The workspace in front's people and roles, as its page lists them: each person's role, whether
/// the workspace is theirs, and what the person at this desktop may change of theirs.
fn governance_of(
    tree: &tilo_desktop_model::Layout,
    workspace: &Workspace,
    person: &str,
    now: u64,
    view: Option<&WorkspaceView>,
) -> Value {
    use tilo_action_policy::roles::governance;
    let names = tilo_session_core::desktop::people::PeopleNames::of(tree, person, None);
    let can_set_role = workspace
        .policy
        .may_change_at(person, governance::SET_ROLE, now);
    let can_remove = workspace
        .policy
        .may_change_at(person, governance::REMOVE_MEMBER, now);
    let can_rename = workspace
        .policy
        .may_change_at(person, governance::RENAME, now);
    let can_invite = workspace
        .policy
        .may_change_at(person, governance::ADD_MEMBER, now);
    let sole_member = workspace.roster().len() <= 1;
    let deletable = sole_member && view.is_some_and(|view| workspace_deletable(view, workspace));
    let people: Vec<Value> = workspace
        .policy
        .people()
        .into_iter()
        .map(|(user, role)| {
            let member = tilo_member_types::MemberId::person(user.clone());
            let owns = workspace.policy.is_owner(&user);
            let theirs = user == person;
            let custom: Vec<String> = workspace
                .policy
                .assigned_roles
                .get(&user)
                .map(|roles| roles.iter().cloned().collect())
                .unwrap_or_default();
            serde_json::json!({
                "person": user,
                "name": names.get(&member).unwrap_or_default(),
                "role": role.key(),
                "role_name": role.name(),
                "owner": owns,
                "administrator": workspace.policy.is_administrator(&user),
                "you": theirs,
                "can_change": can_set_role && !theirs && !owns,
                "can_remove": can_remove && !theirs && !owns,
                "custom_roles": custom,
            })
        })
        .collect();
    let roles: Vec<Value> = tilo_action_policy::Role::ASSIGNABLE
        .iter()
        .map(|role| serde_json::json!({"id": role.key(), "name": role.name()}))
        .collect();
    let custom_roles: Vec<Value> = workspace
        .policy
        .custom_roles
        .iter()
        .map(|(id, name)| serde_json::json!({"id": id, "name": name}))
        .collect();
    // Where the workspace is kept: each holder of it, and what each reads of it. The view keeps
    // them from the workspace's keeper, so a page says where the workspace lives without asking
    // the keeper itself.
    let holders: Vec<Value> = view
        .map(|view| view.holders(&workspace.id().to_string()))
        .unwrap_or_default()
        .into_iter()
        .map(|holder| {
            serde_json::json!({
                "device": holder.device,
                "name": holder.label,
                "reads": holder.reads,
                "cloud": holder.cloud,
            })
        })
        .collect();
    // Who the composer may give a permission to, what it may give, and for how long: the same
    // choices the shell's own permissions tab offers, in its order, read here for the page.
    let can_administer = workspace.may_administer(person);
    let (subjects, permissions, expiries) = grant_composer(workspace, person);
    serde_json::json!({
        "workspace": workspace.id().to_string(),
        "name": workspace.name,
        "you": person,
        "owner": workspace.policy.owner.clone().unwrap_or_default(),
        "can_govern": can_set_role,
        "can_administer": can_administer,
        "can_rename": can_rename,
        "can_invite": can_invite,
        "can_grant": can_administer,
        "can_transfer": workspace.policy.is_owner(person),
        "roles": roles,
        "custom_roles": custom_roles,
        "people": people,
        "holders": holders,
        "subjects": subjects,
        "permissions": permissions,
        "expiries": expiries,
        "sole_member": sole_member,
        "leavable": tree.workspaces.len() > 1 && !sole_member,
        "deletable": deletable,
    })
}

/// The composer's choices for `workspace` read as `person`: who a permission may be given to, what
/// it may allow, and how long it may last, in the order the shell's own permissions tab offers
/// them.
fn grant_composer(workspace: &Workspace, person: &str) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let apps = crate::workspace_settings::Directory::default();
    let subjects: Vec<Value> =
        tilo_session_core::desktop::workspace_settings::grant_recipients(workspace)
            .iter()
            .filter_map(|subject| {
                let key =
                    tilo_session_core::desktop::workspace_settings::grant_recipient_key(subject)?;
                Some(serde_json::json!({
                    "key": key,
                    "label": subject.display(workspace, person, &apps),
                }))
            })
            .collect();
    let choices = |pairs: Vec<(&'static str, String)>| -> Vec<Value> {
        pairs
            .into_iter()
            .map(|(key, label)| serde_json::json!({"key": key, "label": label}))
            .collect()
    };
    let mut permissions = choices(tilo_session_core::desktop::workspace_settings::grant_choices());
    // Driving one of the person's devices, which the composer gives to an app for a device and
    // a set of kinds rather than for a lifetime.
    permissions.push(serde_json::json!({
        "key": "drives",
        "label": t("session-access-grant-drives"),
    }));
    let expiries = choices(tilo_session_core::desktop::workspace_settings::lifetime_choices());
    (subjects, permissions, expiries)
}

/// Whether this session may delete `workspace` from here: the workspace's own view says, where it
/// holds one.
fn workspace_deletable(view: &WorkspaceView, workspace: &Workspace) -> bool {
    view.not_deletable(workspace.id()).is_none()
}

/// The workspace's published documents and their access rules, when this session holds its view.
fn documents_of(workspace: &Workspace, view: Option<&WorkspaceView>) -> Option<Value> {
    let view = view?;
    let mut documents = view.readable(workspace.id());
    // The workspace's own records are no app's document to set rules for.
    documents.retain(|(app, document)| collab_types::workspace_document(app, document).is_none());
    let apps = crate::workspace_settings::Directory::default();
    let scopes =
        collab_types::document_access_scopes(&workspace.policy, &documents, apps.installed_apps());
    let rules = collab_types::document_access_rules(&workspace.policy, &scopes);
    let rows: Vec<Value> = scopes
        .iter()
        .map(|(app, document)| {
            let access: Vec<Value> = rules
                .iter()
                .filter(|rule| &rule.app == app && &rule.document == document)
                .map(|rule| {
                    serde_json::json!({
                        "recipient": rule.recipient,
                        "access": rule.access,
                    })
                })
                .collect();
            serde_json::json!({
                "app": app,
                "document": document,
                "rules": access,
            })
        })
        .collect();
    Some(Value::Array(rows))
}

/// The answers the workspace keeps on each agent, app by app: what one of its people answered for
/// it, where they answered anything.
fn agent_answers_of(workspace: &Workspace) -> Value {
    use tilo_action_policy::agent_answers::AnswerScope;
    use tilo_session_core::desktop::workspace_settings::agent_access::{ANSWERS, KINDS, answer_at};
    let mut pairs: Vec<(String, String)> = workspace
        .policy
        .grants
        .iter()
        .filter_map(|grant| {
            grant
                .grantee
                .as_agent()
                .map(|(agent, person)| (agent.to_owned(), person.to_string()))
        })
        .collect();
    pairs.sort();
    pairs.dedup();
    let mut rows = Vec::new();
    for (agent, person) in pairs {
        let mut apps: Vec<String> = workspace
            .policy
            .grants
            .iter()
            .filter(|grant| {
                grant
                    .grantee
                    .as_agent()
                    .is_some_and(|(named, _)| named == agent)
            })
            .filter_map(|grant| match AnswerScope::of_node(&grant.node)? {
                AnswerScope::App { app }
                | AnswerScope::Kind { app, .. }
                | AnswerScope::Action { app, .. }
                | AnswerScope::Resource { app, .. } => Some(app),
                AnswerScope::Workspace => None,
            })
            .collect();
        apps.sort();
        apps.dedup();
        for app in apps {
            let scope = AnswerScope::app(&app);
            let cells =
                KINDS.map(|kind| answer_at(workspace, (&agent, &person), &[], &scope, kind));
            // An app whose answers are all admission's and none narrowed says nothing the page
            // has to show: it is listed once the person answers for it, or where their answers
            // elsewhere refuse it.
            if !cells.iter().any(|cell| cell.explicit || cell.narrowed) {
                continue;
            }
            let choices = |kind, answer| -> Vec<String> {
                ANSWERS
                    .into_iter()
                    .filter(|choice| {
                        *choice == answer
                            || tilo_action_policy::agent_answers::may_give(
                                Some(&scope),
                                kind,
                                *choice,
                            )
                    })
                    .map(|choice| choice.to_string())
                    .collect()
            };
            rows.push(serde_json::json!({
                "agent": agent,
                "person": person,
                "app": app,
                "read": cells[0].answer.to_string(),
                "change": cells[1].answer.to_string(),
                "outside": cells[2].answer.to_string(),
                "read_explicit": cells[0].explicit,
                "change_explicit": cells[1].explicit,
                "outside_explicit": cells[2].explicit,
                "read_narrowed": cells[0].narrowed,
                "change_narrowed": cells[1].narrowed,
                "outside_narrowed": cells[2].narrowed,
                "read_choices": choices(KINDS[0], cells[0].answer),
                "change_choices": choices(KINDS[1], cells[1].answer),
                "outside_choices": choices(KINDS[2], cells[2].answer),
            }));
        }
    }
    Value::Array(rows)
}

/// The actions the workspace always allows each agent, without asking first: the answers its
/// people gave one action at its action scope, which the person takes back from the agent's row.
fn agent_exceptions_of(workspace: &Workspace) -> Value {
    use tilo_action_policy::agent_answers::AnswerScope;
    use tilo_session_core::desktop::workspace_settings::agent_access::{KINDS, kind_key};
    let mut rows = Vec::new();
    for grant in &workspace.policy.grants {
        if !tilo_action_policy::agent_answers::is_answer(grant)
            || grant.answer != tilo_action_policy::Answer::Allow
        {
            continue;
        }
        let Some((agent, person)) = grant.grantee.as_agent() else {
            continue;
        };
        let Some(AnswerScope::Action { app, action, .. }) = AnswerScope::of_node(&grant.node)
        else {
            continue;
        };
        for kind in KINDS.iter().filter(|kind| grant.kinds.contains(**kind)) {
            rows.push(serde_json::json!({
                "agent": agent,
                "person": person.to_string(),
                "app": app,
                "kind": kind_key(*kind),
                "action": action,
            }));
        }
    }
    Value::Array(rows)
}

/// The agents the workspace in front answers for on a device, each as its row lists it: the agent,
/// its person, the device, whether it may use the device's own services or only looks at them,
/// asking before it changes them, and whether `person` gave that answer, so they may give
/// another. The person lets it on or keeps it off here.
fn agent_devices_of(workspace: &Workspace, person: &str, now: u64) -> Value {
    let context = tilo_action_policy::Context::at_secs(now);
    let rows: Vec<Value> = workspace
        .policy
        .grants
        .iter()
        .filter(|grant| grant.is_live(&context))
        .filter_map(|grant| {
            let (agent, of, device) =
                tilo_action_policy::roles::agent_device_of(grant.id.as_str())?;
            let allows = grant.answer == tilo_action_policy::Answer::Allow;
            // A grant a device wrote before its agents asked lets the agent look, whatever it says.
            let full = allows
                && grant.kinds == tilo_action_types::KindSet::ALL
                && grant.id == tilo_action_policy::roles::agent_device_grant_id(agent, of, &device);
            Some(serde_json::json!({
                "id": grant.id.as_str(),
                "agent": agent,
                "person": of,
                "device": hex::encode(device),
                // An agent that only reads the device looks at it and asks before it changes
                // anything there: letting it on gives it every kind of action unasked.
                "allowed": full,
                "looks": allows && !full,
                "can_change": grant.granted_by.person_id() == Some(person),
            }))
        })
        .collect();
    Value::Array(rows)
}

/// Which app opens each kind of file or link in the workspace in front, for the workspace and for
/// this person, each as the tab shows it.
fn defaults_of(workspace: &Workspace, person: &str) -> Value {
    let candidates = crate::app_icons::app_lists()
        .unwrap_or_default()
        .candidates
        .clone();
    let rows: Vec<Value> = tilo_session_core::desktop::workspace_settings::default_app_choices(
        workspace,
        person,
        &candidates,
    )
    .into_iter()
    .map(|choice| {
        serde_json::json!({
            "resource": choice.resource.as_str(),
            "label": choice.label,
            "workspace": choice.workspace,
            "yours": choice.yours,
        })
    })
    .collect();
    Value::Array(rows)
}

/// One part of a workspace shared out, as the overview lists it: the row's own fields, with the
/// name of a file or folder a grant reaches filled in from the mounts where the node is one of
/// the files tree's records.
fn share_of(
    share: &tilo_workspace_service::workspace_grants::SharedOut,
    paths: &mut Paths,
    mounts: u64,
) -> Value {
    let mut fields = match serde_json::to_value(share) {
        Ok(Value::Object(fields)) => fields,
        _ => serde_json::Map::new(),
    };
    if let Some(name) = file_name_of(&share.node, paths, mounts) {
        fields.insert("what".to_owned(), serde_json::json!(name));
    }
    // A capability on a file record names the record, not where it is mounted: a view opens the
    // file by its path.
    if share.node.is_empty()
        && let Ok(record) = uuid::Uuid::parse_str(&share.path)
        && let Some(path) = paths.of(mounts, *record.as_bytes())
    {
        if let Some(name) = path.file_name() {
            fields.insert("what".to_owned(), serde_json::json!(name.to_string_lossy()));
        }
        fields.insert("path".to_owned(), serde_json::json!(path.to_string_lossy()));
    }
    Value::Object(fields)
}

/// The file or folder name `node` is a record of, where it is one of the files tree's: the name
/// the mount shows it under, which is what a person knows the grant reaches.
fn file_name_of(node: &str, paths: &mut Paths, mounts: u64) -> Option<String> {
    let node = node.parse::<tilo_action_policy::TreePath>().ok()?;
    if node.id_at(tilo_action_policy::Level::App)? != fs_protocol::tree::FILES_APP {
        return None;
    }
    let record = uuid::Uuid::parse_str(node.id_at(tilo_action_policy::Level::Resource)?).ok()?;
    let path = paths.of(mounts, *record.as_bytes())?;
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// One workspace's apps that declare outside capabilities, each capability with whether it goes
/// now and whether this person may turn it; `None` for a workspace none of whose apps does.
/// The grants letting an app drive one of the person's devices in `workspace`, each as the
/// grant row lists it: the app, the device, the kinds it covers and whether `person` may take it
/// back ([`tilo_action_policy::roles::drive_grant`]).
fn drives_of(workspace: &Workspace, person: &str, now: u64) -> Vec<Value> {
    let context = tilo_action_policy::Context::at_secs(now);
    let can_change =
        workspace
            .policy
            .may_change_at(person, tilo_action_policy::roles::governance::REVOKE, now);
    workspace
        .policy
        .grants
        .iter()
        .filter(|grant| grant.answer == tilo_action_policy::Answer::Allow && grant.is_live(&context))
        .filter_map(|grant| {
            let (app, device) = tilo_action_policy::roles::drive_of(grant.id.as_str())?;
            Some(serde_json::json!({
                "id": grant.id.as_str(),
                "workspace": workspace.id().to_string(),
                "workspace_name": workspace.name,
                "app": app,
                "name": crate::app_names::listed_name(app).unwrap_or_else(|| app.to_owned()),
                "device": hex::encode(device),
                "kinds": if grant.kinds == tilo_action_types::KindSet::READ { "read" } else { "all" },
                "can_change": can_change,
            }))
        })
        .collect()
}

fn outside_of(
    workspace: &Workspace,
    person: &str,
    declared: &[(String, Vec<String>)],
    now: u64,
) -> Option<Value> {
    let context = tilo_action_policy::Context::at_secs(now);
    let node = tilo_action_policy::TreePath::workspace(workspace.id().to_string());
    let apps: Vec<Value> = declared
        .iter()
        .filter_map(|(app, capabilities)| {
            let app_node = node.clone().app(app.clone());
            let mut capabilities: Vec<&String> = capabilities.iter().collect();
            capabilities.sort();
            let capabilities: Vec<Value> = capabilities
                .into_iter()
                .map(|capability| {
                    let denial = workspace.policy.grants.iter().find(|grant| {
                        tilo_action_policy::roles::outside_denial_stops(grant, app, capability)
                            && grant.is_live(&context)
                            && context.covers(&grant.node, &app_node)
                    });
                    // The page turns its own capability's denial off and on: one naming the
                    // whole app (a restriction, a manual grant) is another page's to take back.
                    let ours = denial.is_some_and(|grant| {
                        grant.id
                            == tilo_action_policy::roles::outside_capability_grant_id(
                                app, capability,
                            )
                    });
                    let change = if denial.is_none() {
                        tilo_action_policy::roles::governance::GRANT
                    } else {
                        tilo_action_policy::roles::governance::REVOKE
                    };
                    serde_json::json!({
                        "capability": capability,
                        "allowed": denial.is_none(),
                        "can_change": (denial.is_none() || ours)
                            && workspace.policy.may_change_at(person, change, now),
                    })
                })
                .collect();
            if capabilities.is_empty() {
                return None;
            }
            Some(serde_json::json!({
                "app": app,
                "name": crate::app_names::listed_name(app).unwrap_or_else(|| app.clone()),
                "capabilities": capabilities,
            }))
        })
        .collect();
    if apps.is_empty() {
        return None;
    }
    Some(serde_json::json!({
        "workspace": workspace.id().to_string(),
        "workspace_name": workspace.name,
        "apps": apps,
    }))
}

/// One grant the workspace lists, with what a view needs to show and take it back; `None` for a
/// grant that is no file or folder access (an app's network reach, a device capability), which the
/// Permissions tab lists and this view does not.
fn entry_of(
    workspace: &Workspace,
    apps: &dyn AppDirectory,
    person: &str,
    listed: &tilo_session_core::desktop::workspace_settings::ListedPermission,
    now: u64,
    paths: &mut Paths,
    mounts: u64,
) -> Option<Value> {
    let held = workspace
        .policy
        .grants
        .iter()
        .find(|held| held.id.as_str() == listed.id)?;
    let node = &held.node;
    let path = match (
        node.id_at(tilo_action_policy::Level::App),
        node.id_at(tilo_action_policy::Level::Resource),
    ) {
        (Some(app), Some(record)) if app == fs_protocol::tree::FILES_APP => {
            let uuid = uuid::Uuid::parse_str(record).ok()?;
            // The node's address in the workspace's tree, which every view of it names it by;
            // the host path the mount gives it is this device's own name for the same node.
            paths.tree_path(mounts, *uuid.as_bytes())?.to_owned()
        }
        _ => return None,
    };
    let (granted_by_name, granted_by_kind, mine) =
        tilo_session_core::desktop::workspace_settings::granted_by_parts(
            workspace,
            &held.granted_by,
            person,
            apps,
        );
    Some(serde_json::json!({
        "id": listed.id,
        "section": listed.section,
        "holder": listed.holder,
        "allows": listed.allows,
        "expiry": listed.expiry,
        "granted_by": listed.granted_by,
        "app": held.grantee.app_id().unwrap_or_default(),
        "path": path,
        "workspace": workspace.id().to_string(),
        "holder_kind": holder_kind(&held.grantee),
        "granted_by_name": granted_by_name,
        "granted_by_kind": granted_by_kind,
        "granted_by_you": mine,
        "device": false,
        "can_revoke": may_revoke(workspace, person, held, now),
    }))
}

/// What kind of holder a grant names, as a view shows it.
fn holder_kind(grantee: &tilo_action_policy::Grantee) -> &'static str {
    use tilo_action_policy::Grantee;
    match grantee {
        Grantee::Member(tilo_member_types::MemberId::Agent { .. }) => "agent",
        Grantee::Member(_) => "person",
        Grantee::App(_) => "app",
        Grantee::Device(_) => "device",
        Grantee::Program { .. } => "program",
        Grantee::Role(_) | Grantee::CustomRole(_) | Grantee::AnyKey => "role",
    }
}

/// One device-record choice, as an entry of the same list: a file or folder an app was given
/// outside any workspace, which the person who chose it may take back.
fn chosen_entry(key: &AppKey, token: &str, held: &tilo_dialogs::chosen::Chosen) -> Value {
    let name = ::collaboration::local_identity::load()
        .map(|identity| identity.display_name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| t("session-access-you"));
    let allows = match held.kind {
        ChosenKind::Read => t("session-access-allows-read"),
        ChosenKind::Edit | ChosenKind::Save => t("session-access-allows-write"),
        ChosenKind::Folder { write: false } => t("session-access-allows-folder"),
        ChosenKind::Folder { write: true } => t("session-access-allows-folder-write"),
    };
    serde_json::json!({
        "id": format!("chosen:{}:{}:{}", key.workspace(), key.app(), token),
        "section": tilo_session_core::desktop::workspace_settings::RecipientKind::App.section_label(),
        "holder": crate::app_names::claimant(key.app()),
        "allows": allows,
        "expiry": tilo_ui_base::format::lifetime(tilo_action_types::Lifetime::UntilRevoked),
        "granted_by": name,
        "app": key.app(),
        "path": if held.on.is_empty() {
            held.host.to_string_lossy().into_owned()
        } else {
            held.node.clone()
        },
        "workspace": if held.on.is_empty() {
            key.workspace()
        } else {
            held.on.as_str()
        },
        "holder_kind": "app",
        "granted_by_name": name,
        "granted_by_kind": "you",
        "granted_by_you": true,
        "device": true,
        "can_revoke": true,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value};
    use tilo_action_policy::Grantee;
    use tilo_capabilities::Access;
    use tilo_capabilities::CapOverride;
    use tilo_capabilities::DeviceCap;
    use tilo_capabilities::Effect;
    use tilo_capabilities::Scope;
    use tilo_desktop_model::{Layout, Workspace, WorkspaceId};

    use super::*;

    fn workspace_with_caps(sandbox: Vec<CapOverride>) -> Layout {
        let mut workspace = Workspace::new(WorkspaceId::from_u128(7), "settings-access-test");
        workspace.sandbox = sandbox;
        let mut tree = Layout::default();
        tree.workspaces.push(workspace);
        tree
    }

    fn paths() -> Paths {
        Paths::default()
    }

    /// The record index is read on a worker, never on the thread that makes the reading: asking
    /// for a record answers at once with no place, and its place lands, waking the loop and
    /// moving the reading's inputs, once the worker read the mount.
    #[test]
    fn a_records_place_is_read_off_the_loop_and_lands_later() {
        use fs_protocol::projection::{
            DOCUMENT_INDEX_BY_ID_XATTR_PREFIX, DOCUMENT_INDEX_V2_VERSION, DocumentIndexEntryV1,
            DocumentIndexExactV2,
        };
        let mount = tempfile::tempdir().expect("a mount");
        let id = uuid::Uuid::from_u128(0x5eed);
        let exact = DocumentIndexExactV2 {
            schema_version: DOCUMENT_INDEX_V2_VERSION,
            revision: "ab".repeat(32),
            record: DocumentIndexEntryV1 {
                document_id: fs_protocol::files::FileDocumentId(id),
                path: "/Plans/trip.md".into(),
                is_dir: false,
            },
        };
        host_fs::attributes::set(
            mount.path(),
            format!("{DOCUMENT_INDEX_BY_ID_XATTR_PREFIX}{id}"),
            &serde_json::to_vec(&exact).expect("the index entry"),
        )
        .expect("the mount's record index");
        let mut scoped = tilo_test_env::ScopedEnv::new();
        scoped.set("TILO_WORKSPACE_ROOTS", mount.path());
        let (woke, woken) = std::sync::mpsc::channel();
        let woke = Mutex::new(woke);
        let mut paths = Paths::new(Arc::new(move || {
            let _ = woke.lock_recover().send(());
        }));
        let before = paths.revision();
        assert_eq!(
            paths.tree_path(1, *id.as_bytes()),
            None,
            "the caller is answered at once, before the mount was read"
        );
        woken
            .recv()
            .expect("the worker found the record and woke the loop");
        assert!(paths.revision() > before, "the reading is made again");
        assert_eq!(paths.tree_path(1, *id.as_bytes()), Some("Plans/trip.md"));
        assert_eq!(
            paths.of(1, *id.as_bytes()),
            Some(&mount.path().join("Plans/trip.md"))
        );
    }

    /// A wake for a service a test drives itself, which nothing wakes.
    fn test_wake() -> tilo_service::Wake {
        Arc::new(|| {})
    }

    /// Nothing outside is declared: the reading a test of grants alone is made from.
    fn no_outside() -> std::rc::Rc<DeclaredOutside> {
        std::rc::Rc::new(Vec::new)
    }

    /// A workspace whose policy `owner` owns, so a change of its grants is theirs to make.
    fn workspace_owned_by(owner: &str) -> Layout {
        let mut workspace = Workspace::new(WorkspaceId::from_u128(7), "settings-access-test");
        workspace.policy =
            tilo_action_policy::WorkspacePolicy::new(workspace.id().to_string(), owner);
        Layout {
            workspaces: vec![workspace],
            ..Layout::default()
        }
    }

    /// What the packages declare `app` may queue, as `Served` reads it from this device.
    fn declares(app: &str, capabilities: &[&str]) -> Vec<(String, Vec<String>)> {
        vec![(
            app.to_owned(),
            capabilities.iter().map(|one| (*one).to_owned()).collect(),
        )]
    }

    /// The action's arguments, named as the surface declares them.
    fn set_outside_args(workspace: &str, allowed: bool) -> Map<String, Value> {
        Map::from_iter([
            ("workspace".to_owned(), Value::String(workspace.to_owned())),
            ("app".to_owned(), Value::String("so.tilo.mail".to_owned())),
            (
                "capability".to_owned(),
                Value::String("smtp.send".to_owned()),
            ),
            ("allowed".to_owned(), Value::Bool(allowed)),
        ])
    }

    /// What an app was given beyond its documents is said with what it allows, on which
    /// workspace, in the words the workspace's own Permissions tab uses.
    #[test]
    fn an_apps_grant_reads_on_the_workspace_that_gave_it() {
        let tree = workspace_with_caps(vec![
            CapOverride::grant(
                Grantee::person("ada"),
                Scope::FsPath("/photos".into()),
                Access::Write,
            )
            .through("so.tilo.photos"),
            CapOverride::grant(
                Grantee::person("ada"),
                Scope::Device(DeviceCap::DesktopControl),
                Access::Write,
            )
            .through("so.tilo.terminal"),
            // A restriction is not something an app was given.
            CapOverride::new(
                Grantee::person("ada"),
                Scope::NetHost("example.com".into()),
                Effect::Restrict,
                Access::Read,
            )
            .through("so.tilo.browser"),
        ]);
        let read = reading_of(&tree, "ada", &[], &[], &mut paths(), 0);
        assert_eq!(read["known"], serde_json::json!(true));
        // The capabilities are no file access, so this view holds none of them; the Permissions
        // tab still lists them.
        assert_eq!(read["workspaces"], serde_json::json!([]));
    }

    /// A workspace that gave nothing is said so, and a desktop that has opened none says it
    /// cannot check rather than that there are none.
    #[test]
    fn nothing_given_and_nothing_read_are_said_apart() {
        let empty = reading_of(
            &workspace_with_caps(Vec::new()),
            "ada",
            &[],
            &[],
            &mut paths(),
            0,
        );
        assert_eq!(empty["known"], serde_json::json!(true));
        assert_eq!(empty["workspaces"], serde_json::json!([]));
        let unread = reading_of(&Layout::default(), "ada", &[], &[], &mut paths(), 0);
        assert_eq!(unread["known"], serde_json::json!(false));
    }

    /// The workspace in front reads its people with their roles, the owner's role a fact of the
    /// workspace, and the roles a member may be given.
    #[test]
    fn the_workspace_in_front_reads_its_people_and_their_roles() {
        let mut tree = workspace_owned_by("bo");
        tree.active = tree.workspaces[0].id();
        tree.workspaces[0].name = "Harbour".to_owned();
        tree.workspaces[0]
            .policy
            .members
            .insert("cy".to_owned(), tilo_action_policy::Role::Editor.into());
        tree.workspaces[0].members.push(collab_types::Member::named(
            tilo_member_types::MemberId::person("cy"),
            "Cy",
        ));
        let read = reading_of(&tree, "bo", &[], &[], &mut paths(), 0);
        let governance = &read["governance"];
        assert_eq!(
            governance["workspace"],
            serde_json::json!(tree.workspaces[0].id().to_string())
        );
        assert_eq!(governance["name"], serde_json::json!("Harbour"));
        assert_eq!(governance["owner"], serde_json::json!("bo"));
        assert_eq!(governance["can_govern"], serde_json::json!(true));
        let roles: Vec<&str> = governance["roles"]
            .as_array()
            .expect("the roles")
            .iter()
            .filter_map(|role| role["id"].as_str())
            .collect();
        assert_eq!(roles, ["viewer", "commenter", "editor", "moderator"]);
        let people = governance["people"].as_array().expect("the people");
        assert_eq!(people.len(), 2, "the owner and Cy");
        assert_eq!(people[0]["person"], serde_json::json!("bo"));
        assert_eq!(people[0]["role"], serde_json::json!("owner"));
        assert_eq!(
            people[0]["can_change"],
            serde_json::json!(false),
            "the owner's role is a fact of the workspace"
        );
        assert_eq!(people[1]["person"], serde_json::json!("cy"));
        assert_eq!(people[1]["name"], serde_json::json!("Cy"));
        assert_eq!(people[1]["role"], serde_json::json!("editor"));
        assert_eq!(people[1]["can_change"], serde_json::json!(true));
        assert_eq!(people[1]["can_remove"], serde_json::json!(true));
    }

    /// The workspace's own roles are defined, given and removed as the person at this desktop,
    /// and the reading says who holds them.
    #[test]
    fn a_role_of_the_workspaces_own_is_defined_given_and_removed() {
        let mut tree = workspace_owned_by("ada");
        tree.active = tree.workspaces[0].id();
        tree.workspaces[0]
            .policy
            .members
            .insert("cy".to_owned(), tilo_action_policy::Role::Viewer.into());
        let handle = DesktopHandle::new(tree, 1);
        let mut served = Served::new(
            handle,
            "ada".into(),
            None,
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let define = Map::from_iter([
            ("role".to_owned(), serde_json::json!("")),
            ("name".to_owned(), serde_json::json!("Curator")),
        ]);
        served
            .invoke(RESOURCE, "define-role", &define)
            .expect("the role is defined");
        let read = served.read(RESOURCE).expect("the reading");
        let roles = read["governance"]["custom_roles"]
            .as_array()
            .expect("the custom roles");
        assert_eq!(roles.len(), 1);
        assert_eq!(roles[0]["name"], serde_json::json!("Curator"));
        let role = roles[0]["id"].as_str().expect("its id").to_owned();

        let give = Map::from_iter([
            ("person".to_owned(), serde_json::json!("cy")),
            ("role".to_owned(), serde_json::json!(role)),
            ("assigned".to_owned(), serde_json::json!(true)),
        ]);
        served
            .invoke(RESOURCE, "set-custom-role", &give)
            .expect("the role is given");
        let read = served.read(RESOURCE).expect("the reading");
        let cy = read["governance"]["people"]
            .as_array()
            .expect("the people")
            .iter()
            .find(|person| person["person"] == serde_json::json!("cy"))
            .cloned()
            .expect("cy");
        assert_eq!(cy["custom_roles"], serde_json::json!([role]));

        let remove = Map::from_iter([("role".to_owned(), serde_json::json!(role))]);
        served
            .invoke(RESOURCE, "remove-custom-role", &remove)
            .expect("the role is removed");
        let read = served.read(RESOURCE).expect("the reading");
        assert_eq!(read["governance"]["custom_roles"], serde_json::json!([]));
    }

    /// An agent's answers are the workspace's grants on it: setting one shows in the reading, and
    /// taking it back follows the admission again.
    #[test]
    fn an_agents_answers_are_set_and_taken_back_through_the_workspace() {
        let mut tree = workspace_owned_by("ada");
        tree.active = tree.workspaces[0].id();
        let handle = DesktopHandle::new(tree, 1);
        let mut served = Served::new(
            handle,
            "ada".into(),
            None,
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let answer = Map::from_iter([
            ("agent".to_owned(), serde_json::json!("a1")),
            ("person".to_owned(), serde_json::json!("ada")),
            ("app".to_owned(), serde_json::json!("so.tilo.mail")),
            ("kind".to_owned(), serde_json::json!("read")),
            ("answer".to_owned(), serde_json::json!("deny")),
        ]);
        served
            .invoke(RESOURCE, "set-agent-answer", &answer)
            .expect("the answer is given");
        let read = served.read(RESOURCE).expect("the reading");
        let rows = read["agent_answers"].as_array().expect("the answers");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["app"], serde_json::json!("so.tilo.mail"));
        assert_eq!(rows[0]["read"], serde_json::json!("deny"));
        assert_eq!(
            rows[0]["read_explicit"],
            serde_json::json!(true),
            "the answer is the workspace's own, not its admission's"
        );
        assert_eq!(rows[0]["read_narrowed"], serde_json::json!(false));
        let choices = rows[0]["read_choices"].as_array().expect("its choices");
        assert!(
            choices.contains(&serde_json::json!("deny")),
            "the answer it holds is offered: {choices:?}"
        );

        let reset = Map::from_iter([
            ("agent".to_owned(), serde_json::json!("a1")),
            ("person".to_owned(), serde_json::json!("ada")),
            ("app".to_owned(), serde_json::json!("so.tilo.mail")),
        ]);
        served
            .invoke(RESOURCE, "reset-agent-answers", &reset)
            .expect("the answers go back");
        let read = served.read(RESOURCE).expect("the reading");
        assert_eq!(read["agent_answers"], serde_json::json!([]));
    }

    /// An action the person always allows the agent is listed as an exception, and taking it
    /// back removes the answer the workspace kept for that action.
    #[test]
    fn an_always_allowed_action_is_listed_and_taken_back() {
        let mut tree = workspace_owned_by("ada");
        tree.active = tree.workspaces[0].id();
        let handle = DesktopHandle::new(tree, 1);
        let mut served = Served::new(
            handle,
            "ada".to_owned(),
            None,
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let scope = tilo_action_policy::agent_answers::AnswerScope::action(
            "so.tilo.mail",
            "message",
            "send",
        );
        let granted = tilo_action_policy::agent_answers::grant(
            &served
                .handle
                .read(|tree| tree.workspaces[0].policy.workspace.clone()),
            ("a1", "ada"),
            (&scope, tilo_action_types::ActionKind::Outside),
            tilo_action_policy::Answer::Allow,
            Grantee::person("ada"),
        );
        let mut tree = served.handle.read(Clone::clone);
        tree.workspaces[0].policy.grants.push(granted);
        served.handle.replace_tree(tree);
        let read = served.read(RESOURCE).expect("the reading");
        let exceptions = read["agent_exceptions"].as_array().expect("the exceptions");
        assert_eq!(exceptions.len(), 1, "{read}");
        assert_eq!(exceptions[0]["app"], serde_json::json!("so.tilo.mail"));
        assert_eq!(exceptions[0]["action"], serde_json::json!("send"));
        assert_eq!(exceptions[0]["kind"], serde_json::json!("outside"));

        let reset = Map::from_iter([
            ("agent".to_owned(), serde_json::json!("a1")),
            ("person".to_owned(), serde_json::json!("ada")),
            ("app".to_owned(), serde_json::json!("so.tilo.mail")),
            ("kind".to_owned(), serde_json::json!("outside")),
            ("action".to_owned(), serde_json::json!("send")),
        ]);
        served
            .invoke(RESOURCE, "reset-agent-exception", &reset)
            .expect("the exception goes back to asking");
        let read = served.read(RESOURCE).expect("the reading");
        assert_eq!(read["agent_exceptions"], serde_json::json!([]));
    }

    /// A permission is given through the workspace's own governance, the workspace is handed to
    /// another member, and Review activity asks the session to open its history.
    #[test]
    fn a_permission_is_granted_the_workspace_is_handed_over_and_activity_opens() {
        let mut tree = workspace_owned_by("ada");
        tree.active = tree.workspaces[0].id();
        tree.workspaces[0]
            .policy
            .members
            .insert("cy".to_owned(), tilo_action_policy::Role::Viewer.into());
        let handle = DesktopHandle::new(tree, 1);
        let asks = Rc::new(RefCell::new(Vec::new()));
        let mut served = Served::new(
            handle,
            "ada".to_owned(),
            None,
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        )
        .with_asks(Rc::clone(&asks));
        let read = served.read(RESOURCE).expect("the reading");
        let governance = &read["governance"];
        assert_eq!(governance["can_grant"], serde_json::json!(true));
        assert_eq!(governance["can_transfer"], serde_json::json!(true));
        let subjects = governance["subjects"].as_array().expect("the subjects");
        assert!(
            subjects
                .iter()
                .any(|subject| subject["key"] == serde_json::json!("member:cy")),
            "the composer offers Cy: {subjects:?}"
        );
        assert!(
            !governance["permissions"]
                .as_array()
                .expect("the permissions")
                .is_empty(),
            "the composer offers what a permission allows"
        );
        assert!(
            !governance["expiries"]
                .as_array()
                .expect("the expiries")
                .is_empty(),
            "the composer offers how long it lasts"
        );

        let grant = Map::from_iter([
            ("subject".to_owned(), serde_json::json!("member:cy")),
            ("permission".to_owned(), serde_json::json!("read-files")),
        ]);
        served
            .invoke(RESOURCE, "grant", &grant)
            .expect("the permission is given");
        let held = served
            .handle
            .read(|tree| tree.workspaces[0].sandbox.clone());
        assert!(
            held.iter()
                .any(|capability| capability.grantee == Grantee::person("cy")),
            "Cy holds the permission it was given: {held:?}"
        );

        let transfer = Map::from_iter([("person".to_owned(), serde_json::json!("cy"))]);
        served
            .invoke(RESOURCE, "transfer-ownership", &transfer)
            .expect("the workspace is handed over");
        assert!(
            served
                .handle
                .read(|tree| tree.workspaces[0].policy.is_owner("cy")),
            "the workspace is Cy's"
        );

        served
            .invoke(RESOURCE, "review-activity", &Map::new())
            .expect("the activity is asked for");
        assert!(
            asks.borrow()
                .iter()
                .any(|ask| matches!(ask, DesktopAsk::Intent(ChromeIntent::ShowActivity))),
            "the session is asked to open the workspace's activity"
        );
    }

    /// A role change and a removal are the workspace's own: the reading shows the change, and a
    /// member the person may not touch is refused by the workspace's rule.
    #[test]
    fn a_members_role_and_membership_change_through_the_workspace() {
        let mut tree = workspace_owned_by("ada");
        tree.active = tree.workspaces[0].id();
        tree.workspaces[0]
            .policy
            .members
            .insert("cy".to_owned(), tilo_action_policy::Role::Viewer.into());
        let handle = DesktopHandle::new(tree, 1);
        let mut served = Served::new(
            handle,
            "ada".into(),
            None,
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let set_role = Map::from_iter([
            ("person".to_owned(), serde_json::json!("cy")),
            ("role".to_owned(), serde_json::json!("editor")),
        ]);
        served
            .invoke(RESOURCE, SET_ROLE, &set_role)
            .expect("the role changes");
        let read = served.read(RESOURCE).expect("the reading");
        let cy = read["governance"]["people"]
            .as_array()
            .expect("the people")
            .iter()
            .find(|person| person["person"] == serde_json::json!("cy"))
            .cloned()
            .expect("cy");
        assert_eq!(cy["role"], serde_json::json!("editor"));

        let remove = Map::from_iter([("person".to_owned(), serde_json::json!("cy"))]);
        served
            .invoke(RESOURCE, REMOVE_MEMBER, &remove)
            .expect("the member is removed");
        let read = served.read(RESOURCE).expect("the reading");
        assert_eq!(
            read["governance"]["people"]
                .as_array()
                .expect("the people")
                .len(),
            1,
            "only the owner is left"
        );
    }

    /// A device-record choice is listed in the workspace it was chosen in, with the app that holds
    /// it and the path it names.
    #[test]
    fn a_device_record_choice_is_the_apps_file_outside_a_workspace() {
        let mut tree = workspace_with_caps(Vec::new());
        tree.workspaces[0].name = "Ada's".to_owned();
        let workspace = tree.workspaces[0].id().to_string();
        let key = AppKey::new(&workspace, "so.tilo.notes").expect("a key");
        let held = tilo_dialogs::chosen::Chosen {
            reference: PathBuf::from("/run/tilo/chosen/records/t/plan.md"),
            name: "plan.md".to_owned(),
            host: PathBuf::from("/home/ada/plan.md"),
            on: String::new(),
            node: String::new(),
            kind: ChosenKind::Read,
            save_sibling: None,
        };
        let read = reading_of(
            &tree,
            "ada",
            &[(key, "token".to_owned(), held)],
            &[],
            &mut paths(),
            0,
        );
        assert_eq!(read["known"], serde_json::json!(true));
        let grants = read["workspaces"][0]["grants"].as_array().expect("grants");
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0]["device"], serde_json::json!(true));
        assert_eq!(grants[0]["path"], serde_json::json!("/home/ada/plan.md"));
        assert_eq!(grants[0]["app"], serde_json::json!("so.tilo.notes"));
    }

    /// The session publishes the reading on its root and on no other.
    #[test]
    fn the_service_publishes_the_reading_where_a_view_reads_it() {
        let handle = DesktopHandle::new(workspace_with_caps(Vec::new()), 1);
        let served = Served::new(
            handle,
            "ada".into(),
            None,
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let published = served.resources();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].id.as_str(), RESOURCE);
        assert!(
            published[0].actions.iter().any(|spec| spec.id == REVOKE),
            "the view's one action is published"
        );
        assert!(
            published[0]
                .actions
                .iter()
                .any(|spec| spec.id == SET_OUTSIDE),
            "and the app page's capability switch"
        );
        let read = served.read(RESOURCE).expect("the reading");
        assert_eq!(read["known"], serde_json::json!(true));
        assert!(served.read("workspace/content").is_none());
    }

    /// A chosen id names its workspace, app and token, and nothing else does.
    #[test]
    fn a_chosen_id_parses_to_what_takes_it_back() {
        assert_eq!(
            chosen_id("chosen:7:so.tilo.notes:abc"),
            Some(("7".to_owned(), "so.tilo.notes".to_owned(), "abc".to_owned()))
        );
        assert_eq!(chosen_id("chosen:app-id"), None);
        assert_eq!(chosen_id("some-grant"), None);
    }

    /// Each app's declared outside capabilities read on the workspace, each with whether it goes
    /// and whether this person may turn it: nothing about an app no package here declares.
    #[test]
    fn an_apps_outside_capabilities_read_with_what_its_package_declares() {
        let tree = workspace_owned_by("ada");
        let workspace = tree.workspaces[0].id().to_string();
        let declared = declares("so.tilo.mail", &["imap.search", "smtp.send"]);
        let read = reading_of(&tree, "ada", &[], &declared, &mut paths(), 0);
        let outside = &read["outside"][0];
        assert_eq!(
            outside["workspace"],
            serde_json::json!(workspace),
            "the workspace the capabilities are turned in"
        );
        let app = &outside["apps"][0];
        assert_eq!(app["app"], serde_json::json!("so.tilo.mail"));
        assert_eq!(
            app["capabilities"],
            serde_json::json!([
                {"capability": "imap.search", "allowed": true, "can_change": true},
                {"capability": "smtp.send", "allowed": true, "can_change": true},
            ]),
            "each declared capability, in name order, going until it is turned off"
        );
        // A package this device does not carry declares nothing, so it lists nothing.
        let read = reading_of(&tree, "ada", &[], &[], &mut paths(), 0);
        assert_eq!(read["outside"], serde_json::json!([]));
    }

    /// Turning one capability off writes the workspace's denial of that capability alone, and
    /// turning it back on revokes it: the reading says which, and the session's next pass sees it.
    #[test]
    fn turning_a_capability_off_and_on_writes_and_revokes_the_one_grants_denial() {
        let handle = DesktopHandle::new(workspace_owned_by("ada"), 1);
        let workspace = handle.read(|tree| tree.workspaces[0].id().to_string());
        let capability =
            tilo_action_policy::roles::outside_capability_grant_id("so.tilo.mail", "smtp.send");
        let declared = declares("so.tilo.mail", &["imap.search", "smtp.send"]);
        let mut served = Served::new(
            handle.clone(),
            "ada".into(),
            None,
            None,
            std::rc::Rc::new(move || declared.clone()),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let state = |served: &Served| {
            let read = served.read(RESOURCE).expect("the reading");
            read["outside"][0]["apps"][0]["capabilities"].clone()
        };
        assert_eq!(
            state(&served)[1],
            serde_json::json!({"capability": "smtp.send", "allowed": true, "can_change": true})
        );

        served
            .invoke(RESOURCE, SET_OUTSIDE, &set_outside_args(&workspace, false))
            .expect("the capability is turned off");
        assert!(
            served.poll(),
            "the change reaches what the session publishes next"
        );
        let held = state(&served);
        assert_eq!(
            held[1],
            serde_json::json!({"capability": "smtp.send", "allowed": false, "can_change": true}),
            "the capability turned off says so"
        );
        assert_eq!(
            held[0]["allowed"],
            serde_json::json!(true),
            "and the app's other capability still goes"
        );
        let denial = tilo_action_policy::roles::outside_capability_denial(
            &workspace,
            "so.tilo.mail",
            "smtp.send",
            Grantee::person("ada"),
        );
        assert!(
            handle.read(|tree| tree.workspaces[0].policy.grants.contains(&denial)),
            "the denial is the workspace's grant"
        );

        served
            .invoke(RESOURCE, SET_OUTSIDE, &set_outside_args(&workspace, true))
            .expect("the capability is turned back on");
        assert_eq!(
            state(&served)[1],
            serde_json::json!({"capability": "smtp.send", "allowed": true, "can_change": true}),
            "and it goes again"
        );
        assert!(
            handle.read(|tree| tree.workspaces[0]
                .policy
                .grants
                .iter()
                .all(|grant| grant.id != capability)),
            "the denial is taken back"
        );
    }

    /// Adding an emoji answers with how the daemon took the write: the first `:dot:` is added,
    /// and a second one by the same name is refused in the record's own words, never answered
    /// as done.
    #[test]
    fn an_emoji_the_workspace_refuses_is_answered_refused() {
        use crate::daemon_fixture::TestDaemon;
        use tilo_resource::Effect as _;
        let daemon = TestDaemon::start();
        let workspace = tilo_desktop_model::WorkspaceId::from_u128(7);
        daemon.found(workspace, "settings-access-test");
        let person = hex::encode(daemon.certificate().user_public_key);
        let mut tree = workspace_owned_by(&person);
        tree.active = workspace;
        let mut served = Served::new(
            DesktopHandle::new(tree, 1),
            person,
            Some(daemon.view()),
            None,
            no_outside(),
            MountMoves::default(),
            Some(daemon.shell()),
            test_wake(),
        );
        let pictures = tempfile::tempdir().expect("a directory for the picture");
        let path = pictures.path().join("dot.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([200, 40, 90, 255]))
            .save(&path)
            .expect("the picture is written");
        let add = AccessEffect::AddEmoji {
            name: "dot".to_owned(),
            path: path.to_string_lossy().into_owned(),
        };
        let answer = |started| match started {
            Started::Later(pending) => tilo_rt::app()
                .block_on(pending)
                .expect("the runtime runs")
                .expect("the daemon answers the add"),
            Started::Done(_) | Started::Accepted => {
                panic!("an add is answered once the daemon took it")
            }
        };
        let added = answer(
            served
                .invoke(RESOURCE, add.id(), &add.arguments())
                .expect("the add is asked"),
        )
        .expect("the first :dot: is added");
        assert_eq!(added.value, Some(serde_json::json!({ "emoji": "dot" })));
        let refused = answer(
            served
                .invoke(RESOURCE, add.id(), &add.arguments())
                .expect("the second add is asked"),
        );
        assert!(
            matches!(&refused, Err(ApiError::Failed(why)) if why.contains("already an emoji :dot:")),
            "a second :dot: is refused in words: {refused:?}"
        );
    }

    /// Letting an app drive a device is the workspace's own app-grant action: the daemon keeps
    /// the one grant the device decides by, the reading lists it as a row, and taking it back
    /// revokes that same grant.
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one flow: the grant asked, the daemon's policy, the reading and its take-back"
    )]
    fn an_app_let_drive_a_device_is_one_grant_listed_and_taken_back() {
        use crate::daemon_fixture::TestDaemon;
        let daemon = TestDaemon::start();
        let workspace = tilo_desktop_model::WorkspaceId::from_u128(7);
        daemon.found(workspace, "settings-access-test");
        let person = hex::encode(daemon.certificate().user_public_key);
        let mut tree = workspace_owned_by(&person);
        tree.active = workspace;
        let handle = DesktopHandle::new(tree, 1);
        let mut served = Served::new(
            handle.clone(),
            person.clone(),
            Some(daemon.view()),
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let device = [42; 32];
        let args = |kinds: &str, allowed: bool| {
            Map::from_iter([
                ("workspace".to_owned(), Value::String(workspace.to_string())),
                ("app".to_owned(), Value::String("so.tilo.remote".to_owned())),
                ("device".to_owned(), Value::String(hex::encode(device))),
                ("kinds".to_owned(), Value::String(kinds.to_owned())),
                ("allowed".to_owned(), Value::Bool(allowed)),
            ])
        };
        // Ask the action and land its answer, as the action's caller does.
        let land = |started| match started {
            Started::Done(output) => output,
            Started::Accepted => panic!("a grant does not wait to be accepted"),
            Started::Later(pending) => tilo_rt::app()
                .block_on(pending)
                .expect("the runtime runs")
                .expect("the daemon answers the grant")
                .expect("the grant lands"),
        };
        let policy = || {
            tilo_rt::app()
                .block_on(daemon.workspaces().policy_of(&workspace.to_string()))
                .expect("the runtime runs")
                .expect("the workspace's policy reads")
        };
        // The session follows the daemon's change into the workspace it shows.
        let follow = |policy: tilo_action_policy::WorkspacePolicy| {
            let mut tree = handle.read(Clone::clone);
            tree.workspaces[0].policy = policy;
            handle.replace_tree(tree);
        };
        let drives = |policy: &tilo_action_policy::WorkspacePolicy| {
            policy
                .grants
                .iter()
                .filter(|grant| tilo_action_policy::roles::drive_of(grant.id.as_str()).is_some())
                .cloned()
                .collect::<Vec<_>>()
        };

        land(
            served
                .invoke(RESOURCE, SET_DRIVE, &args("read", true))
                .expect("the app may read the device"),
        );
        land(
            served
                .invoke(RESOURCE, SET_DRIVE, &args("all", true))
                .expect("and then do everything there"),
        );
        let granted = tilo_action_policy::roles::drive_grant(
            &workspace.to_string(),
            "so.tilo.remote",
            &device,
            tilo_action_types::KindSet::ALL,
            Grantee::person(person),
        );
        let held = policy();
        assert_eq!(
            drives(&held),
            vec![granted.clone()],
            "one grant, the one the device decides by, its kinds the latest"
        );
        follow(held);
        assert!(served.poll(), "the change reaches the reading");
        let read = served.read(RESOURCE).expect("the reading");
        assert_eq!(
            read["drives"],
            serde_json::json!([{
                "id": granted.id.as_str(),
                "workspace": workspace.to_string(),
                "workspace_name": "settings-access-test",
                "app": "so.tilo.remote",
                "name": crate::app_names::listed_name("so.tilo.remote")
                    .unwrap_or_else(|| "so.tilo.remote".to_owned()),
                "device": hex::encode(device),
                "kinds": "all",
                "can_change": true,
            }])
        );

        land(
            served
                .invoke(RESOURCE, SET_DRIVE, &args("all", false))
                .expect("the grant is taken back"),
        );
        let held = policy();
        assert!(drives(&held).is_empty());
        follow(held);
        served.poll();
        assert_eq!(
            served.read(RESOURCE).expect("the reading")["drives"],
            serde_json::json!([])
        );
        let published = served.resources();
        let set_drive = published[0]
            .actions
            .iter()
            .find(|spec| spec.id == SET_DRIVE)
            .expect("set-drive is published");
        assert!(
            set_drive.contract.is_attended(),
            "an app asking for it raises the person's own question"
        );
        assert!(matches!(
            served.invoke(RESOURCE, SET_DRIVE, &{
                let mut wrong = args("all", true);
                wrong.insert("device".to_owned(), Value::String("laptop".to_owned()));
                wrong
            }),
            Err(ApiError::InvalidArguments(_))
        ));
    }

    /// A capability the app's package does not declare is refused, and writes no grant: the page
    /// lists what is declared, and nothing else is the app's to reach.
    #[test]
    fn a_capability_an_app_does_not_declare_is_refused() {
        let handle = DesktopHandle::new(workspace_owned_by("ada"), 1);
        let workspace = handle.read(|tree| tree.workspaces[0].id().to_string());
        let declared = declares("so.tilo.mail", &["smtp.send"]);
        let mut served = Served::new(
            handle.clone(),
            "ada".into(),
            None,
            None,
            std::rc::Rc::new(move || declared.clone()),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let mut args = set_outside_args(&workspace, false);
        args.insert(
            "capability".to_owned(),
            Value::String("music.stream".to_owned()),
        );
        assert!(matches!(
            served.invoke(RESOURCE, SET_OUTSIDE, &args),
            Err(ApiError::InvalidArguments(_))
        ));
        assert!(
            handle.read(|tree| tree.workspaces[0].policy.grants.iter().all(|grant| {
                tilo_action_policy::roles::outside_capability_of(grant.id.as_str()).is_none()
            }))
        );
    }

    /// A workspace that lands on the shell reaches the reading on the session's next pass, with no
    /// clock between: what the reading is made from is what the shell holds.
    #[test]
    fn a_workspace_that_lands_reaches_the_reading_without_a_clock() {
        let handle = DesktopHandle::new(Layout::default(), 1);
        let mut served = Served::new(
            handle.clone(),
            "ada".into(),
            None,
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        assert!(served.poll(), "the first reading is published");
        assert_eq!(
            served.read(RESOURCE).expect("the reading")["known"],
            serde_json::json!(false)
        );
        assert!(!served.poll(), "nothing moved is no change");
        // The workspace's governance lands on the shell, as the daemon's reading projects it.
        handle.replace_tree(workspace_with_caps(Vec::new()));
        assert!(served.poll(), "a workspace that landed is news");
        assert_eq!(
            served.read(RESOURCE).expect("the reading")["known"],
            serde_json::json!(true)
        );
        assert!(!served.poll(), "nothing moved since is no change");
    }

    /// A file chosen for an app outside any workspace reaches the reading as it is chosen, and
    /// leaves it as it is taken back: the device's record is what the reading follows.
    #[test]
    fn a_choice_made_reaches_the_reading_without_a_clock() {
        let tree = workspace_with_caps(Vec::new());
        let workspace = tree.workspaces[0].id().to_string();
        let table = Arc::new(ChosenTable::new());
        let mut served = Served::new(
            DesktopHandle::new(tree, 1),
            "ada".into(),
            None,
            Some(Arc::clone(&table)),
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        assert!(served.poll(), "the first reading is published");
        assert_eq!(
            served.read(RESOURCE).expect("the reading")["workspaces"],
            serde_json::json!([])
        );
        assert!(!served.poll(), "nothing moved is no change");

        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("plan.md");
        std::fs::write(&file, b"plan").expect("a file");
        let key = AppKey::new(&workspace, "so.tilo.notes").expect("a key");
        table
            .grant(&key, &file, ChosenKind::Read)
            .expect("the person chose it");
        assert!(served.poll(), "a choice made is news");
        let read = served.read(RESOURCE).expect("the reading");
        assert_eq!(read["workspaces"][0]["grants"][0]["app"], "so.tilo.notes");

        let token = table.tokens(&key)[0].clone();
        assert!(table.forget(&key, &token), "the choice is taken back");
        assert!(served.poll(), "a choice taken back is news");
        assert_eq!(
            served.read(RESOURCE).expect("the reading")["workspaces"],
            serde_json::json!([])
        );
    }

    /// A document of an app in the tree of the workspace `tree` names.
    fn document(tree: &Layout, app: &str, kind: &str, id: &str) -> tilo_action_policy::TreePath {
        let workspace = tree.workspaces[0].id().to_string();
        tilo_action_policy::TreePath::workspace(workspace)
            .app(app)
            .kind(kind)
            .resource(id)
    }

    /// A workspace `ada` owns, sharing a folder with Cleo read-only and a document with Bo
    /// writable.
    fn sharing_out() -> Layout {
        let mut tree = workspace_owned_by("ada");
        tree.workspaces[0].named_people([("bo", "Bo"), ("cleo", "Cleo")]);
        tree.workspaces[0].sandbox.push(
            CapOverride::grant(
                Grantee::person("cleo"),
                Scope::FsPath("/var/workspace/brief".into()),
                Access::Read,
            )
            .with_id("cap-brief")
            .granted_by(tilo_member_types::MemberId::person("ada")),
        );
        let plan = document(&tree, "so.tilo.notes", "notes.notebook", "plan");
        let grant = tilo_action_policy::Grant::new(
            "bo-plan",
            Grantee::person("bo"),
            plan,
            tilo_action_types::KindSet::READ_UNDOABLE,
            tilo_action_policy::Answer::Allow,
            Grantee::person("ada"),
        );
        tree.workspaces[0]
            .policy
            .change_all_as_at(
                "ada",
                vec![tilo_action_policy::Change::Grant(grant)],
                tilo_clock::unix_now(),
            )
            .expect("the owner may share");
        tree
    }

    /// What a workspace shares out is part of its access reading: the folder given to Cleo and
    /// the document given to Bo, each with whom holds it and whether they read or write it.
    #[test]
    fn a_workspace_lists_what_it_shares_out_with_whom_and_what_they_may_do() {
        let tree = sharing_out();
        let read = reading_of(&tree, "ada", &[], &[], &mut paths(), 0);
        let shares = read["shares"].as_array().expect("the shares are a list");
        assert_eq!(shares.len(), 2, "{shares:?}");
        let folder = shares
            .iter()
            .find(|share| share["id"] == "cap-brief")
            .expect("the folder is shared");
        assert_eq!(folder["what"], serde_json::json!("brief"));
        assert_eq!(folder["path"], serde_json::json!("/var/workspace/brief"));
        assert_eq!(folder["holder"], serde_json::json!("Cleo"));
        assert_eq!(folder["holder_kind"], serde_json::json!("outside"));
        assert_eq!(folder["access"], serde_json::json!("read"));
        assert_eq!(folder["can_revoke"], serde_json::json!(true));
        let plan = shares
            .iter()
            .find(|share| share["id"] == "bo-plan")
            .expect("the document is shared");
        assert_eq!(plan["what"], serde_json::json!("Notes › Notebook › plan"));
        assert_eq!(plan["holder"], serde_json::json!("Bo"));
        assert_eq!(plan["access"], serde_json::json!("write"));
        assert_eq!(plan["granted_by_you"], serde_json::json!(true));
    }

    /// A member who may not administer the workspace's grants reads none of what it shares out,
    /// though the workspace has a reading.
    #[test]
    fn a_member_who_may_not_see_the_grants_reads_none() {
        let mut tree = sharing_out();
        tree.workspaces[0]
            .policy
            .members
            .insert("vie".to_owned(), tilo_action_policy::Role::Viewer.into());
        let read = reading_of(&tree, "vie", &[], &[], &mut paths(), 0);
        assert_eq!(read["known"], serde_json::json!(true));
        assert_eq!(read["shares"], serde_json::json!([]));
    }

    /// Taking a share back through the action that takes grants back drops its row, the other
    /// one staying: the reading is the workspace's own, never a copy.
    #[test]
    fn taking_a_share_back_through_the_action_removes_its_row() {
        let handle = DesktopHandle::new(sharing_out(), 1);
        let mut served = Served::new(
            handle,
            "ada".into(),
            None,
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let shares = |served: &Served| {
            served.read(RESOURCE).expect("the reading")["shares"]
                .as_array()
                .cloned()
                .expect("the shares are a list")
        };
        assert_eq!(shares(&served).len(), 2);
        served
            .invoke(
                RESOURCE,
                REVOKE,
                &Map::from_iter([("id".to_owned(), serde_json::json!("cap-brief"))]),
            )
            .expect("the owner may take the folder back");
        assert!(
            served.poll(),
            "the change reaches what the session publishes next"
        );
        let after = shares(&served);
        assert_eq!(after.len(), 1, "{after:?}");
        assert_eq!(after[0]["id"], serde_json::json!("bo-plan"));
    }

    /// Whether an agent may use a device is answered only in its row, by the person
    /// (`set-agent-device`). The action that takes grants back refuses it, whoever calls: taken
    /// back, the device would let the agent in again, and an agent kept off could undo it.
    #[test]
    fn taking_back_an_agents_answer_on_a_device_is_refused_and_it_stands() {
        let mut tree = workspace_owned_by("ada");
        let device = [7; 32];
        let kept_off = tilo_action_policy::roles::agent_device_grant(
            &tree.workspaces[0].policy.workspace,
            ("helper", "ada"),
            &device,
            tilo_action_policy::Answer::Deny,
            "ada",
        );
        let id = kept_off.id.clone();
        tree.workspaces[0]
            .policy
            .change_all_as_at(
                "ada",
                vec![tilo_action_policy::Change::Grant(kept_off)],
                tilo_clock::unix_now(),
            )
            .expect("the person keeps their agent off the device");
        let handle = DesktopHandle::new(tree, 1);
        let mut served = Served::new(
            handle.clone(),
            "ada".into(),
            None,
            None,
            no_outside(),
            MountMoves::default(),
            None,
            test_wake(),
        );
        let Err(refused) = served.invoke(
            RESOURCE,
            REVOKE,
            &Map::from_iter([("id".to_owned(), serde_json::json!(id.as_str()))]),
        ) else {
            panic!("an agent's answer on a device is not taken back here");
        };
        assert_eq!(
            refused,
            ApiError::Failed(tilo_session_core::desktop::i18n::t(
                "workspace-settings-refused-agent-device"
            )),
            "it says where the answer is changed"
        );
        served.poll();
        assert!(
            handle.read(|tree| tree.workspaces[0]
                .policy
                .grants
                .iter()
                .any(|grant| grant.id == id)),
            "the agent stays kept off"
        );
    }
}
