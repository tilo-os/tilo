//! The device's one search index, kept by its daemon.
//!
//! An app publishes what it holds on its connection here ([`Publications`]), and the records the
//! device's workspaces hold are read as writes land in them ([`RecordIndex`]): a Rust app's by the
//! app in its record mode, a tilolang app's resources from the workspace's resource store through
//! the app's installed package ([`InstalledPackages`]). Both go into one persistent index under the
//! daemon's state. Every caller
//! the daemon answers (the person's shell, `tilo do`, an agent's `find`) searches that index
//! ([`IndexSearch`]), and is answered only what it may read: each result's record is decided by
//! the device's one reader as every read of it is, and a result of a resource sealed to its
//! readers is answered to them alone.
//!
//! A search by words also finds what is no app's entry ([`Beside`]): the windows on the layouts
//! the caller reads ([`Windows`]), the apps installed here and Settings' pages ([`Installed`]),
//! and the files of the person's home folder ([`HomeFolder`]). The home folder is read by the
//! person's own session alone, never by the daemon, which runs kept out of every home and keeps
//! its state where every person on the machine shares it: the daemon asks the session serving its
//! seat, told what the caller's grant reaches of the folder, and answers without it when no
//! session serves the seat or it does not answer in time.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use tilo_app_host::services::SearchIndexServices;
use tilo_desktop_model::WorkspaceId;
use tilo_workspace_records::search::{Found, IndexWeight};
use tilo_workspace_search::records::{RecordIndex, RecordReader, StoreReader};
use tilo_workspace_search::{AppContentIndex, Beside, IndexSearch, MayRead};
use tilo_workspace_service::workspaces::Workspaces;

/// Where under the daemon's profile the index is kept.
const INDEX_DIR: &str = "state/search/app-content";

/// The device's search index, the reader of its records into it, and the search of it once the
/// broker that decides who reads what serves.
pub(crate) struct DeviceSearch {
    index: Arc<AppContentIndex>,
    search: OnceLock<Arc<IndexSearch>>,
    _records: Arc<RecordIndex>,
}

impl DeviceSearch {
    /// The index kept under `root`, filled with what `copies` hold as `reader` reads it (a
    /// tilolang app's resources as `person` reads them), and with every write they take from now
    /// on.
    pub(crate) fn open(
        root: &Path,
        copies: &Workspaces,
        reader: Arc<dyn RecordReader>,
        person: &str,
    ) -> Arc<Self> {
        let index = AppContentIndex::persistent(root.join(INDEX_DIR));
        let packages = Arc::new(InstalledPackages::new(copies, person));
        let imports = Arc::downgrade(&packages);
        // Subscribe before discovery so writes during the first read are queued.
        let mut writes = copies.document_writes();
        let mut holds = copies.holds_changed();
        let mut mounted = copies.search_copies();
        let records = RecordIndex::start(reader, packages, Arc::clone(&index));
        let following = Arc::downgrade(&records);
        tilo_rt::part().handle().spawn(async move {
            loop {
                let notice = tokio::select! {
                    result = holds.changed() => {
                        let (Ok(()), Some(packages), Some(records)) =
                            (result, imports.upgrade(), following.upgrade()) else { return };
                        let next = packages.copies.search_copies();
                        for (name, copy) in &next {
                            if mounted.get(name) != Some(copy) {
                                records.rescan(name);
                            }
                        }
                        for name in mounted.keys().filter(|name| !next.contains_key(*name)) {
                            records.rescan(name);
                        }
                        mounted = next;
                        continue;
                    }
                    write = writes.recv() => write,
                };
                match notice {
                    Ok(write) => match following.upgrade() {
                        Some(records) => {
                            records.changed(&write.workspace, &write.app, &write.record);
                            if let Some(packages) = imports.upgrade() {
                                for owner in
                                    packages.copies.search_imports(&write.app, &write.record)
                                {
                                    if packages.reads(&owner) {
                                        records.changed(&write.workspace, &owner, &write.record);
                                    }
                                }
                            }
                        }
                        None => return,
                    },
                    // The broadcast cannot name which copy lost a notice.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::debug!(missed, "refreshing held search publications");
                        let Some(records) = following.upgrade() else {
                            return;
                        };
                        for name in mounted.keys() {
                            records.rescan(name);
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        Arc::new(Self {
            index,
            search: OnceLock::new(),
            _records: records,
        })
    }

    /// What an app's publications go into.
    pub(crate) fn publications(&self) -> Arc<dyn SearchIndexServices> {
        Arc::new(Publications(Arc::clone(&self.index)))
    }

    /// Search the index from now on, each result's record decided by `may_read` for the caller
    /// asking, as a read of that record is: a hit it would refuse is left out. A search by words
    /// also answers what `beside` finds.
    pub(crate) fn serve(&self, may_read: MayRead, beside: Vec<Arc<dyn Beside>>) {
        let _ = self.search.set(Arc::new(
            IndexSearch::new(Arc::clone(&self.index), may_read).with_beside(beside),
        ));
    }

    /// The search of the index, once the broker serves.
    pub(crate) fn search(&self) -> Option<Arc<IndexSearch>> {
        self.search.get().cloned()
    }
}

/// The tilolang apps' resources, read from the workspaces' stores through each app's package as
/// this device installed it, verified as a launch verifies it (else as this build carries it),
/// as the device's person reads them: the entries of the store document a change landed in,
/// with no window open.
struct InstalledPackages {
    copies: Workspaces,
    person: String,
}

impl InstalledPackages {
    fn new(copies: &Workspaces, person: &str) -> Self {
        Self {
            copies: copies.clone(),
            person: person.to_owned(),
        }
    }
}

impl StoreReader for InstalledPackages {
    fn workspaces(&self) -> Vec<String> {
        self.copies.stored_workspaces()
    }

    fn records(&self, workspace: &str) -> Result<Vec<(String, String)>, String> {
        self.copies.stored_records(workspace)
    }

    fn record(&self, workspace: &str, app: &str, record: &str) -> Result<Option<Vec<u8>>, String> {
        self.copies.stored_record(workspace, app, record)
    }

    /// An installed tilolang app, or one built into this build that the daemon runs for a
    /// workspace with no package of it installed, or a record kind the system keeps: the device
    /// reads all of them from its workspaces' stores, with no window open.
    fn reads(&self, app: &str) -> bool {
        super::package_runs::runs_in_process(app) || self.copies.reads_record_here(app)
    }

    fn content_owner(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Result<Option<String>, String> {
        self.copies.search_content_owner(workspace, app, record)
    }

    /// A workspace's files tree is one record per chunk, read as one tree: every chunk's write
    /// fills the tree's own slot.
    fn slot(&self, app: &str, record: &str) -> String {
        self.copies.search_slot(app, record)
    }

    fn entries(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Result<Vec<tilo_resource::search_index::IndexEntry>, String> {
        let installed = if super::package_runs::runs_in_process(app) {
            let revoked = super::package_runs::held_revocations(&self.copies, workspace)?;
            Some(super::package_runs::verified_installed(workspace, app, &revoked)?.module)
        } else {
            None
        };
        self.copies
            .record_entries_of(workspace, app, record, installed.as_ref(), &self.person)
    }
}

/// An app's search entries, published on its connection to the daemon, into the device's index.
struct Publications(Arc<AppContentIndex>);

impl SearchIndexServices for Publications {
    fn publish(
        &self,
        workspace: WorkspaceId,
        app: &str,
        record: &str,
        delta: &[u8],
    ) -> Result<(), String> {
        self.0.publish(&workspace.to_string(), app, record, delta)
    }
}

/// How long a search waits for the person's session to answer for their home folder before it
/// answers without it: the session reads its own index off its loop, so this bounds only a
/// session that stopped answering, never a search's ordinary answer.
const HOME_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);

/// The device setting a caller's reach of the person's home folder is decided at, in the
/// person's own workspace: `devices/<device>/settings/home` of Settings, as every device setting
/// is decided. The person reaches it as its owner; anyone else, an agent of theirs included, only
/// through a grant there that names them.
pub(crate) const HOME_SETTING: &str = "home";

/// The person's home folder, found through the session serving the device's seat: the only part
/// of the device that reads it. The daemon decides what the caller's grant reaches of it and tells
/// the session, which reads no further.
pub(crate) struct HomeFolder {
    seat: tilo_app_host::seat::Seat,
    copies: Workspaces,
    broker: std::sync::Weak<tilo_app_host::collab_app_broker::AppBrokerState>,
    /// The device, whose setting the reach is decided at.
    device: [u8; 32],
    /// The device's person, by their root: whose own workspace keeps the grants.
    person: [u8; 32],
}

impl HomeFolder {
    pub(crate) fn new(
        seat: tilo_app_host::seat::Seat,
        copies: &Workspaces,
        broker: std::sync::Weak<tilo_app_host::collab_app_broker::AppBrokerState>,
        device: [u8; 32],
        person: [u8; 32],
    ) -> Self {
        Self {
            seat,
            copies: copies.clone(),
            broker,
            device,
            person,
        }
    }
}

/// What `caller`'s grant reaches of the person's home folder, decided at [`HOME_SETTING`] in the
/// person's own `workspace` by the decision every action of theirs is decided by: the workspace's
/// grants, and the answers the person gave an agent of theirs, a refusal among them. All of it,
/// or nothing.
async fn home_reach(
    copies: &Workspaces,
    caller: &tilo_actions::remote::Caller,
    workspace: &str,
    (device, person): ([u8; 32], [u8; 32]),
) -> tilo_workspace_records::search::HomeGrant {
    use tilo_workspace_records::search::HomeGrant;
    // Waits only for the person's own workspace still opening, never for a write.
    let _ = copies.policy_of(workspace).await;
    let Some(own) = WorkspaceId::parse(workspace).and_then(|id| copies.workspace_now(id)) else {
        // Before the person's own workspace opens here, nobody's answers are kept to decide
        // with: the home folder is its person's alone, acting as themselves.
        let theirs = caller.acting().person_id() == Some(hex::encode(person).as_str());
        return if theirs {
            HomeGrant::whole()
        } else {
            HomeGrant::default()
        };
    };
    let node = tilo_workspace_service::workspaces::server_controls::settings_node(
        workspace,
        &device,
        HOME_SETTING,
    );
    let answer = tilo_broker_core::BrokerActor::for_caller(caller).answer_in(
        &own,
        &node,
        tilo_action_types::ActionKind::Read,
        tilo_clock::unix_now(),
    );
    if answer == tilo_action_policy::Answer::Allow {
        HomeGrant::whole()
    } else {
        HomeGrant::default()
    }
}

impl Beside for HomeFolder {
    fn find(
        &self,
        caller: &tilo_actions::remote::Caller,
        needle: &str,
    ) -> tilo_actions::remote::Pending<Vec<Found>> {
        // No session serves the seat: nothing of the home folder is read, and nothing waits.
        if !self.seat.served() {
            return tilo_actions::remote::Pending::ready(Vec::new());
        }
        let (done, answer) = tilo_actions::remote::pending();
        let (seat, copies, caller) = (self.seat.clone(), self.copies.clone(), caller.clone());
        let broker = self.broker.clone();
        let keys = (self.device, self.person);
        let needle = needle.to_owned();
        let workspace = tilo_server_protocol::servers::person_workspace_id(&self.person);
        tilo_rt::part().handle().spawn(async move {
            // Reading the home setting in the person's own workspace does not
            // by itself admit the agent to this device in the workspace it acts in.
            let admitted = || {
                !caller.acting().is_agent()
                    || broker
                        .upgrade()
                        .is_some_and(|state| state.agent_reads_this_device(&caller))
            };
            let grant = home_reach(&copies, &caller, &workspace, keys).await;
            if grant.is_empty() || !admitted() {
                done.complete(Vec::new());
                return;
            }
            let asked = seat.call(
                tilo_app_host::seat::calls::HOME_FILES,
                tilo_app_host::seat::calls::FIND,
                serde_json::to_value(tilo_workspace_records::search::HomeFind { needle, grant })
                    .unwrap_or_default(),
            );
            let mut found: Vec<Found> = match tokio::time::timeout(HOME_WITHIN, asked).await {
                Ok(Ok(found)) => serde_json::from_value(found).unwrap_or_else(|error| {
                    tracing::warn!(%error, "the session's home files do not read");
                    Vec::new()
                }),
                Ok(Err(error)) => {
                    tracing::debug!(%error, "the session answered no home files");
                    Vec::new()
                }
                Err(_) => {
                    tracing::warn!("the session did not answer for the home folder in time");
                    Vec::new()
                }
            };
            // A search may still be running when the person withdraws either grant.
            if !found.is_empty()
                && caller.acting().is_agent()
                && (home_reach(&copies, &caller, &workspace, keys)
                    .await
                    .is_empty()
                    || !admitted())
            {
                found.clear();
            }
            done.complete(found);
        });
        answer
    }
}

/// The windows on the layouts of the workspaces a caller reads: the person's, of every workspace
/// this device keeps, and anyone else's of the one they act in. Each opens by the layout's own
/// `activate`.
pub(crate) struct Windows {
    workspaces: std::sync::Weak<super::workspaces::ServiceWorkspaces>,
    titles: super::layout::Titles,
    /// Whether a caller reads a workspace's layout: the device's one decision of who reads a
    /// record.
    may_read: MayRead,
}

impl Windows {
    pub(crate) fn new(
        workspaces: &Arc<super::workspaces::ServiceWorkspaces>,
        titles: super::layout::Titles,
        may_read: MayRead,
    ) -> Self {
        Self {
            workspaces: Arc::downgrade(workspaces),
            titles,
            may_read,
        }
    }
}

impl Beside for Windows {
    fn find(
        &self,
        caller: &tilo_actions::remote::Caller,
        needle: &str,
    ) -> tilo_actions::remote::Pending<Vec<Found>> {
        let Some(workspaces) = self.workspaces.upgrade() else {
            return tilo_actions::remote::Pending::ready(Vec::new());
        };
        let layouts = super::layout::DeviceLayouts::new(Arc::clone(&workspaces));
        let asked: Vec<String> = if layouts.person_of(caller) == layouts.device_person()
            && caller.acting().is_person()
        {
            workspaces
                .workspaces()
                .into_iter()
                .map(|kept| kept.id().to_string())
                .collect()
        } else {
            caller.workspace().map(str::to_owned).into_iter().collect()
        };
        let (done, answer) = tilo_actions::remote::pending();
        let (caller, needle) = (caller.clone(), needle.to_owned());
        let (titles, may_read) = (Arc::clone(&self.titles), Arc::clone(&self.may_read));
        tilo_rt::part().handle().spawn(async move {
            let mut readable = Vec::new();
            for workspace in asked {
                let key = tilo_workspace_search::IndexKey::new(
                    tilo_desktop_model::ownership::DESKTOP_APP,
                    &workspace,
                    tilo_desktop_model::ownership::DESKTOP_DOCUMENT,
                );
                if may_read(&caller, &key).await {
                    readable.push(workspace);
                }
            }
            let found = tokio::task::spawn_blocking(move || {
                readable
                    .iter()
                    .flat_map(|workspace| {
                        windows_of(&layouts, workspace, &caller, &titles, &needle)
                    })
                    .collect()
            })
            .await
            .unwrap_or_default();
            done.complete(found);
        });
        answer
    }
}

/// The windows on `workspace`'s layout, as `caller` reads it, that `needle` names by what the
/// shell calls them.
fn windows_of(
    layouts: &super::layout::DeviceLayouts,
    workspace: &str,
    caller: &tilo_actions::remote::Caller,
    titles: &super::layout::Titles,
    needle: &str,
) -> Vec<Found> {
    let read = layouts.read(workspace, caller, titles.as_ref());
    let places: Vec<tilo_desktop_model::reading::LayoutPlaceReading> = read
        .pointer("/layout/places")
        .cloned()
        .and_then(|places| serde_json::from_value(places).ok())
        .unwrap_or_default();
    places
        .into_iter()
        .filter(|place| !place.leaving)
        .filter_map(|place| {
            let rank = tilo_workspace_search::rank_of(
                needle,
                &[(place.name.as_str(), IndexWeight::Title)],
            )?;
            let mut arguments = serde_json::Map::new();
            arguments.insert("window".to_owned(), place.key.clone().into());
            Some(Found {
                resource: super::layout::RESOURCE.to_owned(),
                kind: tilo_workspace_records::search::FOUND_WINDOW.to_owned(),
                label: place.name,
                open: Some("activate".to_owned()),
                arguments,
                app: Some(super::layout::APP.to_owned()),
                workspace: Some(workspace.to_owned()),
                key: Some(format!("window:{workspace}:{}", place.key)),
                rank: Some(rank),
                ..Found::default()
            })
        })
        .collect()
}

/// The apps installed here and Settings' pages and settings, found by what they are called: each
/// opened in the workspace the caller acts in, the person's own when they act in none.
pub(crate) struct Installed {
    apps: Arc<crate::apps::Apps>,
    /// The device's person's own workspace.
    own: String,
}

impl Installed {
    pub(crate) fn new(apps: Arc<crate::apps::Apps>, person: &[u8; 32]) -> Self {
        Self {
            apps,
            own: tilo_server_protocol::servers::person_workspace_id(person),
        }
    }
}

impl Beside for Installed {
    fn find(
        &self,
        caller: &tilo_actions::remote::Caller,
        needle: &str,
    ) -> tilo_actions::remote::Pending<Vec<Found>> {
        let workspace = caller
            .workspace()
            .filter(|_| !caller.acting().is_person())
            .map_or_else(|| self.own.clone(), str::to_owned);
        let (done, answer) = tilo_actions::remote::pending();
        let (apps, needle) = (Arc::clone(&self.apps), needle.to_owned());
        tilo_rt::part().handle().spawn(async move {
            let found = tokio::task::spawn_blocking(move || {
                let mut found = apps_named(&apps, &workspace, &needle);
                found.extend(
                    settings_store::search::Settings::new(workspace.as_str()).found(&needle),
                );
                found
            })
            .await
            .unwrap_or_default();
            done.complete(found);
        });
        answer
    }
}

/// The apps with a window installed here that `needle` names, by their names in every language
/// and the words people know them by, each opening in `workspace`.
fn apps_named(apps: &crate::apps::Apps, workspace: &str, needle: &str) -> Vec<Found> {
    apps.installed()
        .iter()
        .filter(|app| app.has_gui)
        .filter_map(|app| {
            let mut fields = vec![(app.display_name.as_str(), IndexWeight::Title)];
            fields.extend(
                app.localized_names
                    .values()
                    .map(|name| (name.as_str(), IndexWeight::Title)),
            );
            fields.extend(
                app.keywords
                    .iter()
                    .map(|word| (word.as_str(), IndexWeight::Metadata)),
            );
            let rank = tilo_workspace_search::rank_of(needle, &fields)?;
            let id = app.app_id.to_string();
            Some(Found {
                resource: format!("{}{id}", tilo_actions::remote::APPLICATION_RESOURCE_PREFIX),
                kind: tilo_workspace_records::search::FOUND_APP.to_owned(),
                label: app.display_name.clone(),
                open: Some(tilo_actions::remote::APPLICATION_OPEN_ACTION.to_owned()),
                app: Some(id),
                workspace: Some(workspace.to_owned()),
                rank: Some(rank),
                ..Found::default()
            })
        })
        .collect()
}
