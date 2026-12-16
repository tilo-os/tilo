//! The record kinds the system keeps, as one declaration: the type that judges each, the surface
//! the service declares it by wherever it starts, and what search reads of it.
//!
//! A kind is a row here, never a reader of its own: the generic reader in
//! [`tilo_resource::search_index::rows`] reads every kind's items from the record's JSON, and only
//! the workspace's files — a tree kept in chunks — are walked by [`tree_entries`].

use std::sync::OnceLock;

use tilo_resource::search_index::{IndexKind, RowOpen, RowSpec, rows};
use tilo_resource::{Resource, ResourceKind, surface::Surface};

use super::person_workspace::{connected, device_answers, devices};
use super::{blocked, membership, region, servers};

/// One record kind the system keeps.
pub struct SystemRecord {
    /// The app that keeps it.
    pub app: &'static str,
    /// The type that reads and judges it.
    pub kind: fn() -> ResourceKind,
    /// The compiled surface the service declares it by.
    pub surface: fn() -> Surface,
    /// Its id in a workspace, when it is not the one its kind derives.
    #[cfg(feature = "agents")]
    pub fixed: Option<&'static str>,
    /// Whether this device answers the actions of its typed resources
    /// (`resource_actions::Declared`).
    pub answers: bool,
    /// Whether only the workspace's owner and its administrators act on it: what keeps all of
    /// the workspace, such as its backups, is theirs to set.
    pub governed: bool,
    /// What search reads of it; `None` for a record with no rows.
    pub rows: Option<&'static RowSpec>,
    /// How a row of it opens.
    pub open: Option<&'static RowOpen>,
    /// The record is a workspace's files: one tree kept in chunks, read whole from the store.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    pub tree: bool,
}

/// The devices' rows: one per device, titled by the name the person gave it.
static DEVICES_ROWS: RowSpec = RowSpec {
    items: "devices",
    title: &["name"],
    fields: &["agent"],
    skipped: None,
    kind: IndexKind::Device,
};

/// The accounts' rows: one per account, titled as the account goes by.
static ACCOUNTS_ROWS: RowSpec = RowSpec {
    items: "accounts",
    title: &["display_name", "name"],
    fields: &["type_id", "account", "issuer"],
    skipped: None,
    kind: IndexKind::Account,
};

/// The directory's rows: one per person of the workspace, found by how they are reached.
static CONTACTS_ROWS: RowSpec = RowSpec {
    items: "people",
    title: &["label"],
    fields: &["emails", "phones"],
    skipped: Some("removed"),
    kind: IndexKind::Person,
};

/// Where Settings publishes the actions that open one of its panes, and the pages that show the
/// person's devices and the accounts.
const SETTINGS_RESOURCE: &str = "tl:so.tilo.settings";
const OPEN_PANE: &str = "open_pane";

static DEVICES_OPEN: RowOpen = RowOpen {
    app: tilo_app_id::apps::SETTINGS,
    resource: Some(SETTINGS_RESOURCE),
    action: OPEN_PANE,
    arguments: &[("page", "devices_access")],
};

static ACCOUNTS_OPEN: RowOpen = RowOpen {
    app: tilo_app_id::apps::SETTINGS,
    resource: Some(SETTINGS_RESOURCE),
    action: OPEN_PANE,
    arguments: &[("page", "external_accounts")],
};

/// A person of the directory opens in Contacts at their own page: the window publishes what it
/// shows and answers `open` there, so the row opens the identity, not the list.
static CONTACTS_OPEN: RowOpen = RowOpen {
    app: tilo_app_id::apps::CONTACTS,
    resource: None,
    action: "open",
    arguments: &[],
};

/// A record of the app `app`, of the type `R`: its id `fixed` where it is not its kind's,
/// whether this device answers its actions, and what search reads of it.
fn typed<R: Resource>(
    app: &'static str,
    #[cfg(feature = "agents")] fixed: Option<&'static str>,
    answers: bool,
    reading: Option<(&'static RowSpec, &'static RowOpen)>,
) -> SystemRecord {
    let (rows, open) = reading.map_or((None, None), |(rows, open)| (Some(rows), Some(open)));
    SystemRecord {
        app,
        kind: ResourceKind::of::<R>,
        surface: tilo_resource::surface::surface_of::<R>,
        #[cfg(feature = "agents")]
        fixed,
        answers,
        governed: false,
        rows,
        open,
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        tree: false,
    }
}

/// `record`, which only the workspace's owner and its administrators act on.
#[cfg(not(target_arch = "wasm32"))]
const fn governed(mut record: SystemRecord) -> SystemRecord {
    record.governed = true;
    record
}

/// A record of `R` that answers search with the rows `$rows`, opened through `$open`.
macro_rules! reading {
    ($ty:ty, $app:expr, $fixed:expr, $answers:expr, $rows:expr, $open:expr) => {
        typed::<$ty>(
            $app,
            #[cfg(feature = "agents")]
            $fixed,
            $answers,
            Some((&$rows, &$open)),
        )
    };
}

/// A record of `R` that publishes no rows of its own.
macro_rules! kept {
    ($ty:ty, $app:expr, $fixed:expr, $answers:expr) => {
        typed::<$ty>(
            $app,
            #[cfg(feature = "agents")]
            $fixed,
            $answers,
            None,
        )
    };
}

/// Every record kind the system keeps, declared wherever the service starts.
#[must_use]
pub fn records() -> &'static [SystemRecord] {
    static RECORDS: OnceLock<Vec<SystemRecord>> = OnceLock::new();
    RECORDS.get_or_init(|| {
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut records = held_records();
        #[cfg(not(target_arch = "wasm32"))]
        records.extend(kept_records());
        records
    })
}

/// The person's own records and the workspace's: the kinds a typed action of theirs founds and
/// changes, and what a workspace's owner alone keeps of it.
fn held_records() -> Vec<SystemRecord> {
    vec![
        reading!(
            devices::Devices,
            devices::DEVICES.0,
            Some(devices::DEVICES.1),
            true,
            DEVICES_ROWS,
            DEVICES_OPEN
        ),
        kept!(
            device_answers::DeviceAnswers,
            device_answers::DEVICE_ANSWERS.0,
            Some(device_answers::DEVICE_ANSWERS.1),
            true
        ),
        kept!(blocked::Blocked, blocked::BLOCKED.0, None, false),
        reading!(
            connected::ConnectedAccounts,
            connected::CONNECTED.0,
            None,
            false,
            ACCOUNTS_ROWS,
            ACCOUNTS_OPEN
        ),
        kept!(region::Region, region::REGION.0, None, false),
        kept!(servers::Servers, servers::SERVERS.0, None, false),
        kept!(servers::floor::Floor, servers::SERVERS.0, None, false),
        kept!(servers::removals::Removals, servers::SERVERS.0, None, false),
        kept!(
            membership::Ownership,
            membership::OWNERSHIP.0,
            Some(membership::OWNERSHIP.1),
            false
        ),
        kept!(
            tilo_user_identity::workspace_list::WorkspaceList,
            tilo_user_identity::workspace_list::APP,
            Some(tilo_user_identity::workspace_list::RESOURCE),
            true
        ),
        kept!(
            tilo_workspace_agent::WorkspaceAgents,
            tilo_workspace_agent::OWNER,
            None,
            true
        ),
        // What a workspace's members ask it to take in, which any of them asks and whoever may
        // write there answers.
        kept!(
            super::record_offers::RecordOffers,
            super::record_offers::APP,
            None,
            true
        ),
    ]
}

/// The records the system keeps for apps, and the workspace's own files.
fn kept_records() -> Vec<SystemRecord> {
    #[cfg_attr(
        not(feature = "files"),
        allow(
            unused_mut,
            reason = "the tree is the last row, and only Files reads one"
        )
    )]
    let mut records = vec![
        kept!(
            tilo_workspace_emoji::WorkspaceEmoji,
            tilo_workspace_emoji::OWNER,
            None,
            true
        ),
        reading!(
            tilo_contact_directory::ContactDirectory,
            tilo_app_id::apps::CONTACTS,
            None,
            true,
            CONTACTS_ROWS,
            CONTACTS_OPEN
        ),
        kept!(
            crate::environment::VmEnvironment,
            crate::environment::VM_APP,
            None,
            false
        ),
        reading!(
            accounts::person::AccountList,
            tilo_app_id::apps::SETTINGS,
            None,
            false,
            ACCOUNTS_ROWS,
            ACCOUNTS_OPEN
        ),
        governed(kept!(
            super::backups::BackupPlans,
            super::backups::PLANS.0,
            Some(super::backups::PLANS.1),
            true
        )),
        kept!(
            super::vault_entries::WorkspaceVaultEntries,
            super::vault::APP,
            Some(tilo_app_id::passwords::VAULT_RECORD),
            false
        ),
    ];
    #[cfg(feature = "files")]
    records.push(SystemRecord {
        app: fs_protocol::tree::FILES_APP,
        kind: ResourceKind::of::<fs_protocol::tree::FilesTree>,
        surface: fs_protocol::tree::declared,
        #[cfg(feature = "agents")]
        fixed: None,
        answers: false,
        governed: false,
        rows: None,
        open: Some(&FILES_OPEN),
        tree: true,
    });
    records
}

/// A file of the workspace opens in Files at its path.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
static FILES_OPEN: RowOpen = RowOpen {
    app: fs_protocol::tree::FILES_APP,
    resource: Some("tl:so.tilo.file-explorer"),
    action: "show",
    arguments: &[],
};

/// The declaration of `app`'s `kind`, when the system keeps one.
#[must_use]
pub fn of(app: &str, kind: &str) -> Option<&'static SystemRecord> {
    records()
        .iter()
        .find(|record| record.app == app && (record.kind)().kind() == kind)
}

/// Whether `app` keeps any record kind the system declares here.
#[must_use]
pub fn keeps(app: &str) -> bool {
    records().iter().any(|record| record.app == app)
}

/// Declare every record kind the system keeps where the service starts: those a workspace record
/// is for are declared from their type (`declare_system`); the person's own records are kept as
/// their app's surface, one surface per app holding all of its kinds.
///
/// # Errors
/// A surface does not compile into the file the app's records are judged by.
pub(crate) fn declare(surfaces: &collab_types::app_surface::Surfaces) -> Result<(), String> {
    use std::collections::BTreeMap;
    let mut packages: BTreeMap<&'static str, Vec<Surface>> = BTreeMap::new();
    for record in records() {
        let surface = (record.surface)();
        let kept = collab_types::WORKSPACE_DOCUMENTS
            .iter()
            .any(|known| known.app == record.app && known.kind == surface.kind);
        if kept {
            surfaces.declare_system(record.app, surface);
        } else {
            packages.entry(record.app).or_default().push(surface);
        }
    }
    for (app, resources) in packages {
        let file = collab_types::surface::canonical(&serde_json::json!({ "resources": resources }));
        super::keep_surface(surfaces, app, file.as_bytes())?;
    }
    Ok(())
}

/// The record `record` of `app`'s `kind` in the store, as it publishes it to search: each row its
/// [`RowSpec`] names, opened through its [`RowOpen`].
///
/// # Errors
/// The type does not read the record, or its rows do not read.
///
/// `store` takes the workspace's store, which is held only while a document is taken out of it:
/// the document is read with the store let go, so a write to the workspace, the
/// changes another device hands over among them, never waits for search to read the whole tree.
pub(crate) fn entries<G>(
    store: &dyn Fn() -> G,
    app: &str,
    kind: &str,
    record: &str,
) -> Result<Option<Vec<tilo_resource::search_index::IndexEntry>>, String>
where
    G: std::ops::DerefMut<Target = tilo_resource_store::Store>,
{
    let Some(declared) = of(app, kind) else {
        return Ok(None);
    };
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    if declared.tree {
        return tree_entries(store, declared).map(Some);
    }
    let Some(spec) = declared.rows else {
        return Ok(Some(Vec::new()));
    };
    let bytes = store()
        .content_bytes(kind, record)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("{record} holds nothing here"))?;
    let doc = tilo_resource::Doc::load(&bytes).map_err(|error| error.to_string())?;
    let state = (declared.kind)()
        .read(&doc)
        .map_err(|error| error.to_string())?;
    let value = (declared.kind)()
        .to_json(&*state)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        tilo_resource::search_index::merged_by_key(rows(&value, kind, spec, declared.open))
            .into_iter()
            .filter_map(tilo_resource::search_index::IndexEntry::bounded)
            .collect(),
    ))
}

/// The workspace's files, read as one tree from its index record and every chunk the store holds:
/// one row per file and folder the workspace still has, titled by its name, found by its path, and
/// opened in Files at that path.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn tree_entries<G>(
    store: &dyn Fn() -> G,
    declared: &SystemRecord,
) -> Result<Vec<tilo_resource::search_index::IndexEntry>, String>
where
    G: std::ops::DerefMut<Target = tilo_resource_store::Store>,
{
    use fs_protocol::tree::{TreeChunks, file_resource, folder_resource, live_files};
    use tilo_resource::search_index::{IndexAction, MAX_ENTRIES, index_entry};
    use tilo_resource::{SearchEntry, SearchWeight};
    let kind = (declared.kind)().kind();
    let held: Vec<String> = store().ids_of(kind).map(str::to_owned).collect();
    let mut chunks = TreeChunks::default();
    // A chunk at a time: the store is held to take each chunk and let go before it is read.
    for id in held {
        let bytes = store()
            .content_bytes(kind, &id)
            .map_err(|error| error.to_string())?;
        let Some(bytes) = bytes else {
            continue;
        };
        chunks
            .read_resource(&id, &bytes)
            .map_err(|error| error.to_string())?;
    }
    let tree = chunks.tree();
    let mut found = Vec::new();
    for live in live_files(&tree) {
        if found.len() >= MAX_ENTRIES {
            break;
        }
        if live.name.trim().is_empty() {
            continue;
        }
        let resource = match live.node.kind {
            fs_protocol::files::FileNodeKind::Directory => folder_resource(&live.path),
            fs_protocol::files::FileNodeKind::File => file_resource(&live.path),
        };
        let entry = SearchEntry {
            anchor: Some(resource),
            title: live.name.clone(),
            subtitle: Some(live.path.clone()),
            fields: vec![(live.path.clone(), SearchWeight::Subtitle)],
            kind: Some(IndexKind::File),
            ..SearchEntry::default()
        };
        let Some(mut indexed) = index_entry(&entry, "", &|_| true) else {
            continue;
        };
        if let Some(open) = declared.open {
            indexed.action = Some(IndexAction {
                app: Some(open.app.to_owned()),
                resource: open.resource.map_or_else(
                    || format!("tl:{}:{}", open.app, indexed.resource),
                    str::to_owned,
                ),
                action: open.action.to_owned(),
                arguments: std::collections::BTreeMap::from([(
                    "path".to_owned(),
                    serde_json::Value::String(live.path.clone()),
                )]),
            });
        }
        found.push(indexed);
    }
    Ok(tilo_resource::search_index::merged_by_key(found)
        .into_iter()
        .filter_map(tilo_resource::search_index::IndexEntry::bounded)
        .collect())
}
