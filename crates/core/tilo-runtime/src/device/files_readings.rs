//! A folder of a workspace's tree, as this device publishes it to the views that follow it:
//! `files/folder~<path>`, `files/folder~` for the workspace's own folder, and `files/trash` for
//! what its trash holds.
//!
//! The reading is what Files' own `list` answers — the folder, what it holds, and where the next
//! page starts — read where this device keeps the tree
//! ([`FilesTreePuts::read`](tilo_app_host::services::FilesTreePuts::read)) and made again
//! whenever the workspace takes a write of the tree, whichever device wrote it. A view renders
//! it, so what a person sees is the workspace's folder and never a copy of it.
//!
//! Who reads it is decided by the workspace's own grants on the tree's records, as the listing
//! the broker serves is decided ([`reach_of`]): a caller the workspace does not let read its
//! files is answered nothing, and a watching view is asked again when the tree changes, so a
//! grant taken back is a folder that stops reading.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use fs_protocol::tree::{self, FILES_APP};
use serde_json::{Map, Value};
use tilo_action_policy::Context;
use tilo_app_host::services::Caller;
use tilo_app_host::services::{PublishedResources, Reading, ResourceWatch};
use tilo_broker_core::BrokerActor;
use tilo_lock::MutexRecover as _;
use tilo_member_types::PersonId;
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::files::access;
use tilo_workspace_service::workspaces::ResourceWrite;
use tokio::sync::{mpsc, oneshot};

use super::local_files::Folders;

/// The folders of the workspaces this device keeps, as it publishes them.
pub(crate) struct Readings {
    folders: Arc<dyn Folders>,
    /// The watches this provider minted, by id, each with the task that ends when it does.
    watches: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
    next_watch: AtomicU64,
}

/// The folders of the workspaces `folders` keeps, as this device publishes them.
pub(crate) fn published(folders: &Arc<dyn Folders>) -> Arc<dyn PublishedResources> {
    Arc::new(Readings {
        folders: Arc::clone(folders),
        watches: Mutex::default(),
        next_watch: AtomicU64::new(0),
    })
}

/// Who reads `caller`'s view: the caller the instance's view was opened for, when the dispatch
/// admitted one (an agent reading the app's window, a page showing it), decided by its own
/// grants; the device's person only at their own window, when no one else is the caller.
fn reader(folders: &dyn Folders, caller: &Caller) -> Option<BrokerActor> {
    match &caller.opened_for {
        Some(opened) => Some(BrokerActor::for_caller(opened)),
        None => PersonId::parse(&folders.person())
            .ok()
            .map(BrokerActor::person),
    }
}

/// What `caller` reaches of `workspace`'s `tree` now, by the one decision on each item, decided
/// for the caller ([`reader`]) as the broker's listing decides it: an agent by its own grants
/// within its person's, an app within its own reach. `None` when no one reads.
fn reach_of<'t>(
    folders: &dyn Folders,
    caller: &Caller,
    workspace: &str,
    tree: &'t access::TreeIndex<'t>,
) -> Option<access::TreeReach<'t>> {
    let held = folders.workspace(workspace)?;
    let actor = reader(folders, caller)?;
    let context = context(folders);
    Some(actor.with_authority_in(&held, |authority| {
        access::TreeReach::of_authority(authority, tree, &context)
    }))
}

/// Whether the caller holds a rule on an item of `workspace`'s tree: without one, what they may
/// do to every item is what they may do to the tree, and the tree need not be read to decide it.
fn rules_on_items(folders: &dyn Folders, caller: &Caller, workspace: &str) -> bool {
    let (Some(held), Some(actor)) = (folders.workspace(workspace), reader(folders, caller)) else {
        return false;
    };
    let context = context(folders);
    actor.with_authority_in(&held, |authority| {
        access::names_items(authority.ruled_nodes(&context))
    })
}

/// The time `folders` reads now, as a grant's lifetime is decided at.
fn context(folders: &dyn Folders) -> Context<'static> {
    Context::at_time(
        std::time::SystemTime::UNIX_EPOCH
            .checked_add(std::time::Duration::from_secs(folders.now()))
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH),
    )
}

/// Every node of `workspace`'s tree as `(id, path, folder)`: the items a share can be given on,
/// each by where it stands now.
fn tree_of(folders: &dyn Folders, workspace: &str) -> Option<Vec<(String, String, bool)>> {
    let puts = folders.puts()?;
    let id = WorkspaceId::parse(workspace)?;
    puts.entries(id, "", true).ok().map(|entries| {
        entries
            .into_iter()
            .map(|entry| (entry.id, entry.path, entry.folder))
            .collect()
    })
}

/// The folder the reading `resource` names, and what it asks the tree's `list`: a folder by its
/// path, or the trash.
fn asked(resource: &str) -> Option<(String, Map<String, Value>)> {
    if resource == tree::TRASH_READING {
        return Some((
            String::new(),
            Map::from_iter([("trash".to_owned(), true.into())]),
        ));
    }
    let path = tree::folder_of_reading(resource)?.to_owned();
    let arguments = Map::from_iter([("folder".to_owned(), Value::String(path.clone()))]);
    Some((path, arguments))
}

/// What the folder `resource` names holds, as the workspace's tree has it now.
fn reading(folders: &dyn Folders, caller: &Caller, resource: &str) -> Result<Value, String> {
    let (_, arguments) = asked(resource)
        .ok_or_else(|| format!("`{resource}` is no folder of a workspace's tree"))?;
    let workspace = caller.workspace.as_str();
    let id = WorkspaceId::parse(workspace).ok_or("that workspace has no id this device reads")?;
    let puts = folders
        .puts()
        .ok_or_else(|| crate::i18n::t("files-not-served"))?;
    // What the reader reaches, as the one decision on each item answers it: a member whose role
    // is over the whole workspace reads every entry but what a Deny keeps from them, and one let
    // into items alone reads theirs. The tree is read only where an item holds a rule for them.
    let (trash, items) = if rules_on_items(folders, caller, workspace) {
        let trash = access::trashed(&mut |arguments| puts.read(id, tree::LIST, arguments))?;
        let items =
            tree_of(folders, workspace).ok_or_else(|| crate::i18n::t("files-not-served"))?;
        (trash, items)
    } else {
        (Vec::new(), Vec::new())
    };
    let tree = access::TreeIndex::new(workspace, &items).with_trash(&trash);
    let reach = reach_of(folders, caller, workspace, &tree)
        .filter(access::TreeReach::reads_any)
        .ok_or_else(|| crate::i18n::t("files-read-refused"))?;
    // A folder kept from the reader reads exactly as one that is not there, and a trashed entry
    // is checked by the folders it was deleted from, as a folder's entry is by where it is.
    let listing = reach.list(&arguments, &mut |arguments| {
        puts.read(id, tree::LIST, arguments)
    })?;
    Ok(as_shown(listing))
}

/// `listing` as a view reads it: each entry's `changed` as a time, and a trashed entry's `path`
/// where it stood.
///
/// The tree names a time in milliseconds since the epoch. A record's `time` is the second it
/// fell in, and a reader (a record's own insert, `tilo_clock`'s strict parse) takes the whole
/// second alone, so the millisecond is dropped here rather than handed on and refused.
fn as_shown(mut listing: Value) -> Value {
    let Some(entries) = listing.get_mut("entries").and_then(Value::as_array_mut) else {
        return listing;
    };
    for entry in entries {
        if let Some(map) = entry.as_object_mut()
            && let Some(was) = map.remove("was")
        {
            map.insert("path".to_owned(), was);
        }
        let Some(ms) = entry.get("changed").and_then(Value::as_i64) else {
            continue;
        };
        let seconds = ms.div_euclid(1000);
        if let Some(at) = jiff::Timestamp::from_second(seconds)
            .ok()
            .map(|at| Value::String(at.to_string()))
            && let Some(map) = entry.as_object_mut()
        {
            map.insert("changed".to_owned(), at);
        }
    }
    listing
}

/// The bytes a reading travels as: what the folder holds, or why it does not read.
fn encoded(reading: Result<Value, String>, folder: &str) -> Option<Vec<u8>> {
    let value = match reading {
        Ok(value) => value,
        // A folder that does not read says why in its own field, without a list of entries.
        Err(why) => serde_json::json!({ "folder": folder, "error": why }),
    };
    match serde_json::to_vec(&value) {
        Ok(bytes) => Some(bytes),
        Err(error) => {
            tracing::warn!(%error, "a folder reading does not encode");
            None
        }
    }
}

/// Whether `write` changed the tree of `workspace`: a write of one of its records, the tree's
/// own or a chunk of it.
fn wrote_tree(write: &ResourceWrite, workspace: &str) -> bool {
    if write.workspace != workspace || write.app != FILES_APP {
        return false;
    }
    // A write received through the store names the document holding the tree record.
    let record = match collab_types::store_content_resource(&write.record) {
        Some((tree::TREE_KIND, id)) => id,
        Some(_) => return false,
        None => &write.record,
    };
    tree::chunk_of_record(record).is_some()
}

/// Wait until `workspace`'s tree changed: `Some` to read the folder again, and `None` when the
/// workspace's writes ended and no reading comes after.
async fn tree_wrote(
    writes: &mut tokio::sync::broadcast::Receiver<ResourceWrite>,
    workspace: &str,
) -> Option<()> {
    loop {
        match writes.recv().await {
            Ok(write) if !wrote_tree(&write, workspace) => {}
            // A write of the tree, or some that went by unheard: one of them may be its.
            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => return Some(()),
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
        }
    }
}

impl PublishedResources for Readings {
    fn snapshot(
        &self,
        caller: &Caller,
        resource: &str,
    ) -> oneshot::Receiver<Result<Reading, String>> {
        let (answer, answered) = oneshot::channel();
        let Some((folder, _)) = asked(resource) else {
            let _ = answer.send(Ok((0, None)));
            return answered;
        };
        let folders = Arc::clone(&self.folders);
        let caller = caller.clone();
        let resource = resource.to_owned();
        // The tree is read on a thread of its own, as the broker's listing reads it: its read
        // waits for the workspace's records, which this device's runtime serves meanwhile.
        std::thread::spawn(move || {
            let reading = encoded(reading(&*folders, &caller, &resource), &folder);
            let revision = super::reading::revision(reading.as_deref());
            let _ = answer.send(Ok((revision, reading)));
        });
        answered
    }

    fn watch(
        &self,
        caller: &Caller,
        resource: &str,
        sink: mpsc::UnboundedSender<runtime_collab::wire::Event>,
    ) -> Result<ResourceWatch, String> {
        let Some((folder, _)) = asked(resource) else {
            return Err(format!("this device publishes no `{resource}` resource"));
        };
        let workspace = caller.workspace.clone();
        let id = self.next_watch.fetch_add(1, Ordering::Relaxed);
        let folders = Arc::clone(&self.folders);
        let caller = caller.clone();
        let resource: Arc<str> = Arc::from(resource);
        let task = tilo_rt::part().handle().spawn(async move {
            // Follow the workspace's writes before reading it, so a change between the two is
            // not missed: each write of the tree makes the reading again.
            let mut writes = folders.writes();
            // The reading last sent: a write of another folder leaves this one as it was, and
            // a follower that already has it is not told again.
            let mut sent = 0;
            loop {
                // The tree is read on a thread of its own, as the broker's listing reads it:
                // its read waits for the workspace's records, which the runtime serves meanwhile.
                let (read, read_now) = oneshot::channel();
                let (keeper, asked, at, named) = (
                    Arc::clone(&folders),
                    caller.clone(),
                    resource.clone(),
                    folder.clone(),
                );
                let spawned = std::thread::Builder::new()
                    .name("tilo-folder-reading".to_owned())
                    .spawn(move || {
                        let _ = read.send(encoded(reading(&*keeper, &asked, &at), &named));
                    });
                let held = match spawned {
                    Ok(_) => read_now.await.ok().flatten(),
                    Err(error) => {
                        tracing::warn!(%error, "a folder reading is not read");
                        None
                    }
                };
                let revision = super::reading::revision(held.as_deref());
                if revision != sent {
                    sent = revision;
                    if sink
                        .send(runtime_collab::wire::Event::Reading {
                            resource: resource.to_string(),
                            revision,
                            reading: held,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                if tree_wrote(&mut writes, &workspace).await.is_none() {
                    return;
                }
            }
        });
        self.watches.lock_recover().insert(id, task.abort_handle());
        Ok(ResourceWatch::new(id))
    }

    fn unwatch(&self, watch: ResourceWatch) {
        let task = self.watches.lock_recover().remove(&watch.id());
        if let Some(task) = task {
            task.abort();
        }
    }

    fn takes_actions(&self, _resource: &str) -> bool {
        false
    }

    fn invoke(
        &self,
        _caller: &Caller,
        resource: &str,
        action: &str,
        _arguments: Vec<u8>,
    ) -> oneshot::Receiver<runtime_collab::wire::Receipt> {
        let (answer, answered) = oneshot::channel();
        let _ = answer.send(runtime_collab::wire::Receipt::Refused {
            code: "unknown_action".to_owned(),
            message: format!("`{resource}` answers no `{action}`: a folder is read, and changed through Files' verbs"),
        });
        answered
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tilo_action_policy::Answer;

    #[tokio::test]
    async fn folder_watch_follows_tree_records_and_their_stored_content() {
        for chunk in [0, 1] {
            let id = tree::chunk_document_id(chunk);
            let document =
                tilo_resource_store::content_id(collab_types::EVERY_MEMBER, tree::TREE_KIND, &id);
            let other = tilo_resource_store::content_id(
                collab_types::EVERY_MEMBER,
                collab_types::store::WORKSPACE_MEMBERS_KIND,
                &id,
            );
            for (record, expected) in [(id, Some(())), (document, Some(())), (other, None)] {
                let (send, mut writes) = tokio::sync::broadcast::channel(1);
                let write = ResourceWrite {
                    workspace: "studio".into(),
                    app: FILES_APP.into(),
                    record,
                    together: Arc::default(),
                };
                let mut elsewhere = send.subscribe();
                send.send(write).unwrap();
                drop(send);
                assert_eq!(tree_wrote(&mut writes, "studio").await, expected);
                assert_eq!(tree_wrote(&mut elsewhere, "elsewhere").await, None);
            }
        }
    }

    /// A folder's entry names its time in milliseconds; a record keeps the second it fell in.
    /// `Shared plan.md` is listed with `new_file`'s own time, and Files#show then opens it.
    #[test]
    fn a_folders_entry_names_its_changed_time_to_the_second_a_record_keeps() {
        let listing = serde_json::json!({
            "folder": "",
            "entries": [{
                "id": "n1", "name": "plan.md", "path": "Shared plan.md", "kind": "file",
                "size": 20, "changed": 1_796_170_828_639_i64,
            }],
            "from": 0, "next": null, "total": 1,
        });
        let shown = as_shown(listing);
        let text = shown["entries"][0]["changed"]
            .as_str()
            .expect("a time reads as text");
        assert_eq!(text, "2026-12-02T00:20:28Z", "the second it fell in");
        tilo_clock::calendar::check_time(text).expect("a time a record keeps");
    }

    use tilo_action_policy::{Grant, WorkspacePolicy};
    use tilo_action_types::KindSet;
    use tilo_app_host::services::{FilesEntry, FilesPutCall, FilesTreePuts};
    use tilo_desktop_model::Workspace;
    use tilo_server_protocol::WorkspaceId;

    const ME: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const OWNER: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    /// The workspace's folder, with the entries it holds and the reading Files' LIST answers.
    struct Tree {
        workspace: Workspace,
        entries: Vec<(String, String, bool)>,
        /// What the trash holds: `(id, where it was, folder)`.
        trashed: Vec<(String, String, bool)>,
    }

    /// The page of `entries` `arguments` asks for, as Files' `list` answers it: at most `limit`
    /// (and never more than its most) from `from`, with where the next starts and how many in all.
    fn page_of(entries: Vec<Value>, arguments: &serde_json::Map<String, Value>) -> Value {
        let place = |key| {
            arguments
                .get(key)
                .and_then(Value::as_u64)
                .map(|at| usize::try_from(at).unwrap())
        };
        let total = entries.len();
        let from = place("from").unwrap_or(0).min(total);
        let limit = place("limit").unwrap_or(tilo_fs::namespace::MOST_LISTED);
        let to = from
            .saturating_add(limit.clamp(1, tilo_fs::namespace::MOST_LISTED))
            .min(total);
        let entries: Vec<Value> = entries
            .into_iter()
            .skip(from)
            .take(to.saturating_sub(from))
            .collect();
        serde_json::json!({ "entries": entries, "from": from, "next": (to < total).then_some(to), "total": total })
    }

    impl FilesTreePuts for Tree {
        fn put(
            &self,
            _workspace: WorkspaceId,
            _arguments: &serde_json::Map<String, Value>,
            _call: Option<FilesPutCall<'_>>,
            _confirm: &tilo_app_host::services::FilesConfirm<'_>,
        ) -> Result<Value, String> {
            Err("a put is not this test's".to_owned())
        }

        fn entries(
            &self,
            _workspace: WorkspaceId,
            folder: &str,
            below: bool,
        ) -> Result<Vec<FilesEntry>, String> {
            Ok(self
                .entries
                .iter()
                .filter(|(_, path, _)| {
                    let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
                    parent == folder || (below && path.starts_with(folder))
                })
                .map(|(id, path, folder)| FilesEntry {
                    path: path.clone(),
                    folder: *folder,
                    id: id.clone(),
                })
                .collect())
        }

        fn read(
            &self,
            _workspace: WorkspaceId,
            action: &str,
            arguments: &serde_json::Map<String, Value>,
        ) -> Result<Value, String> {
            if action != tree::LIST {
                return Err("this test reads a folder".to_owned());
            }
            if arguments.get("trash") == Some(&Value::Bool(true)) {
                let trashed = (self.trashed.iter())
                    .map(|(id, was, folder)| {
                        serde_json::json!({
                            "id": id,
                            "name": was.rsplit_once('/').map_or(was.as_str(), |(_, name)| name),
                            "was": was,
                            "kind": if *folder { "folder" } else { "file" },
                            "changed": 0,
                        })
                    })
                    .collect();
                let mut page = page_of(trashed, arguments);
                page["trash"] = true.into();
                return Ok(page);
            }
            let folder = arguments
                .get("folder")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let entries: Vec<Value> = self
                .entries
                .iter()
                .filter(|(_, path, _)| {
                    let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
                    parent == folder
                })
                .map(|(id, path, folder)| {
                    serde_json::json!({
                        "id": id,
                        "name": path.rsplit_once('/').map_or(path.as_str(), |(_, name)| name),
                        "path": path,
                        "kind": if *folder { "folder" } else { "file" },
                        "size": 1,
                        "changed": 0,
                    })
                })
                .collect();
            let mut page = page_of(entries, arguments);
            page["folder"] = folder.into();
            Ok(page)
        }

        fn change(
            &self,
            _workspace: WorkspaceId,
            _verb: &str,
            _arguments: &serde_json::Map<String, Value>,
            _call: Option<FilesPutCall<'_>>,
            _confirm: &tilo_app_host::services::FilesConfirm<'_>,
        ) -> Result<Value, String> {
            Err("a change is not this test's".to_owned())
        }
    }

    struct Folders {
        tree: Arc<Tree>,
        online: std::sync::atomic::AtomicBool,
        writes: tokio::sync::broadcast::Sender<ResourceWrite>,
    }

    impl Folders {
        fn new(policy: WorkspacePolicy, entries: Vec<(String, String, bool)>) -> Self {
            let id = policy.workspace.clone();
            let mut workspace = Workspace::new(WorkspaceId::parse(&id).unwrap(), "Home");
            workspace.policy = policy;
            Self {
                online: std::sync::atomic::AtomicBool::new(true),
                writes: tokio::sync::broadcast::channel(1).0,
                tree: Arc::new(Tree {
                    workspace,
                    entries,
                    trashed: Vec::new(),
                }),
            }
        }

        /// [`Self::new`], its trash holding `trashed`: `(id, where it was, folder)`.
        fn with_trash(
            policy: WorkspacePolicy,
            entries: Vec<(String, String, bool)>,
            trashed: Vec<(String, String, bool)>,
        ) -> Self {
            let folders = Self::new(policy, entries);
            let tree = Arc::into_inner(folders.tree).unwrap();
            Self {
                tree: Arc::new(Tree { trashed, ..tree }),
                ..folders
            }
        }
    }

    impl super::Folders for Folders {
        fn workspace(&self, id: &str) -> Option<Workspace> {
            (self.tree.workspace.id().to_string() == id).then(|| self.tree.workspace.clone())
        }

        fn now(&self) -> u64 {
            1
        }

        fn puts(&self) -> Option<Arc<dyn FilesTreePuts>> {
            self.online
                .load(Ordering::Relaxed)
                .then(|| self.tree.clone() as Arc<dyn FilesTreePuts>)
        }

        fn writes(&self) -> tokio::sync::broadcast::Receiver<ResourceWrite> {
            self.writes.subscribe()
        }

        fn person(&self) -> String {
            ME.to_owned()
        }
    }

    /// A person's read share of `node` in the workspace `policy` is about.
    fn share(policy: &mut WorkspacePolicy, node: &str) {
        policy.grants.push(Grant::new(
            "share:one",
            tilo_action_policy::Grantee::person(ME),
            collab_types::receipt::node_scope(&policy.workspace, node),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(OWNER),
        ));
    }

    fn caller(workspace: &str) -> Caller {
        Caller {
            app_id: "so.tilo.file-explorer".to_owned(),
            workspace: workspace.to_owned(),
            opened_for: Some(
                tilo_actions::remote::Caller::local_person(ME).in_workspace(workspace),
            ),
        }
    }

    fn entry_paths(listing: &Value) -> Vec<String> {
        listing["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["path"].as_str().unwrap().to_owned())
            .collect()
    }

    /// A person shared one file of a folder reads that file alone: the listing says the folder
    /// holds the file they were let into, and not the one beside it.
    #[test]
    fn a_member_shared_one_file_reads_only_it() {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        share(&mut policy, "record:notes");
        let folders = Folders::new(
            policy.clone(),
            vec![
                ("record:trip".into(), "Trip".into(), true),
                ("record:notes".into(), "Trip/notes.md".into(), false),
                ("record:other".into(), "Trip/other.md".into(), false),
            ],
        );
        let listing = reading(&folders, &caller(&id), "files/folder~Trip")
            .expect("a person let into a file reads the folder that holds it");
        assert_eq!(entry_paths(&listing), ["Trip/notes.md"], "{listing}");
    }

    /// A person the workspace lets read all its files reads every entry, and one with no share
    /// reads no folder at all.
    #[test]
    fn a_role_over_the_workspace_reads_everything_and_a_stranger_nothing() {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        policy.grants.push(Grant::new(
            "role:viewer",
            tilo_action_policy::Grantee::person(ME),
            tilo_action_policy::TreePath::workspace(id.clone()),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(OWNER),
        ));
        let entries = vec![
            ("record:notes".into(), "Trip/notes.md".into(), false),
            ("record:other".into(), "Trip/other.md".into(), false),
        ];
        let folders = Folders::new(policy, entries.clone());
        let listing = reading(&folders, &caller(&id), "files/folder~Trip")
            .expect("a viewer reads the folder");
        assert_eq!(entry_paths(&listing), ["Trip/notes.md", "Trip/other.md"]);

        let nothing = Folders::new(WorkspacePolicy::new(id.clone(), OWNER), entries);
        assert!(
            reading(&nothing, &caller(&id), "files/folder~Trip").is_err(),
            "a person with no share reads no folder"
        );
    }

    /// A workspace whose viewer role and one share are the device person's, and nobody else's.
    fn read_by_the_devices_person() -> (String, WorkspacePolicy, Folders) {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        policy.grants.push(Grant::new(
            "role:viewer",
            tilo_action_policy::Grantee::person(ME),
            tilo_action_policy::TreePath::workspace(id.clone()),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(OWNER),
        ));
        share(&mut policy, "record:notes");
        let folders = trip(policy.clone());
        (id, policy, folders)
    }

    fn trip(policy: WorkspacePolicy) -> Folders {
        let entries = vec![
            ("record:trip".into(), "Trip".into(), true),
            ("record:notes".into(), "Trip/notes.md".into(), false),
            ("record:other".into(), "Trip/other.md".into(), false),
        ];
        Folders::new(policy, entries)
    }

    fn opened_for(workspace: &str, opened: tilo_actions::remote::Caller) -> Caller {
        Caller {
            app_id: "so.tilo.file-explorer".to_owned(),
            workspace: workspace.to_owned(),
            opened_for: Some(opened.in_workspace(workspace)),
        }
    }

    /// Whom a view was opened for reads by their own grants, never as the device's person.
    #[test]
    fn an_agent_or_visitor_with_no_grant_reads_no_folder_on_a_persons_device() {
        let (id, _, folders) = read_by_the_devices_person();
        let callers = [
            (
                "the device person's own agent",
                tilo_actions::remote::Caller::local_agent("agent-a", ME),
            ),
            (
                "another person's agent",
                tilo_actions::remote::Caller::local_agent("agent-b", OWNER),
            ),
            ("a visitor", tilo_actions::remote::Caller::visitor([7; 32])),
        ];
        let read: Vec<_> = callers
            .into_iter()
            .filter_map(|(who, opened)| {
                let read = reading(&folders, &opened_for(&id, opened), "files/folder~Trip");
                read.ok().map(|listing| (who, entry_paths(&listing)))
            })
            .collect();
        assert!(read.is_empty(), "read as the device's person: {read:?}");
        // The device's person reads as themselves, at their own window as in a view opened for them.
        for own in [
            caller(&id),
            Caller {
                opened_for: None,
                ..caller(&id)
            },
        ] {
            let listing = reading(&folders, &own, "files/folder~Trip").unwrap();
            assert_eq!(entry_paths(&listing), ["Trip/notes.md", "Trip/other.md"]);
        }
    }

    /// An agent reads what its own grants let it: all of a folder by a read grant, the one item
    /// shared with it alone, and nothing once its person stopped it.
    #[test]
    fn an_agent_reads_by_its_own_grants_and_a_stopped_one_reads_nothing() {
        let (id, mut policy, _) = read_by_the_devices_person();
        let agent = || tilo_actions::remote::Caller::local_agent("agent-a", ME);
        let read = |policy: &WorkspacePolicy| {
            reading(
                &trip(policy.clone()),
                &opened_for(&id, agent()),
                "files/folder~Trip",
            )
            .map(|listing| entry_paths(&listing))
        };
        let mut shared = policy.clone();
        shared.grants.push(Grant::new(
            "share:agent",
            tilo_action_policy::Grantee::agent("agent-a", ME),
            fs_protocol::file_action::node_scope(&id, "record:other"),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(ME),
        ));
        assert_eq!(read(&shared).unwrap(), ["Trip/other.md"]);
        policy.grants.push(Grant::new(
            "agent:reads",
            tilo_action_policy::Grantee::agent("agent-a", ME),
            tilo_action_policy::TreePath::workspace(id.clone()),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(ME),
        ));
        assert_eq!(read(&policy).unwrap(), ["Trip/notes.md", "Trip/other.md"]);
        let stop = tilo_action_policy::agent_answers::stop_grant(&id, "agent-a", ME);
        policy.grants.push(stop);
        let stopped = read(&policy);
        assert!(stopped.is_err(), "a stopped agent read {stopped:?}");
    }

    /// A stopped agent reads no folder of the device's person, through the share path: an item
    /// shared with the agent alone is not read once its person stopped it.
    #[test]
    fn a_stopped_agent_reads_no_folder_through_a_share() {
        let (id, mut policy, _) = read_by_the_devices_person();
        policy.grants.push(Grant::new(
            "share:agent",
            tilo_action_policy::Grantee::agent("agent-a", ME),
            fs_protocol::file_action::node_scope(&id, "record:other"),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(ME),
        ));
        policy
            .grants
            .push(tilo_action_policy::agent_answers::stop_grant(
                &id, "agent-a", ME,
            ));
        let read = reading(
            &trip(policy),
            &opened_for(
                &id,
                tilo_actions::remote::Caller::local_agent("agent-a", ME),
            ),
            "files/folder~Trip",
        );
        assert!(
            read.is_err(),
            "a stopped agent read an item shared with it: {read:?}"
        );
    }

    /// A stopped agent reads no folder of the device's person, through the only-their-items
    /// path: the person reads one item alone, and an agent a read over the workspace would let
    /// in is stopped all the same.
    #[test]
    fn a_stopped_agent_reads_none_of_the_device_persons_items() {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        share(&mut policy, "record:notes");
        policy.grants.push(Grant::new(
            "agent:reads",
            tilo_action_policy::Grantee::agent("agent-a", ME),
            tilo_action_policy::TreePath::workspace(id.clone()),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(ME),
        ));
        policy
            .grants
            .push(tilo_action_policy::agent_answers::stop_grant(
                &id, "agent-a", ME,
            ));
        let read = reading(
            &trip(policy),
            &opened_for(
                &id,
                tilo_actions::remote::Caller::local_agent("agent-a", ME),
            ),
            "files/folder~Trip",
        );
        assert!(
            read.is_err(),
            "a stopped agent read the person's items: {read:?}"
        );
    }

    /// Another member's agent on the device reads what the workspace grants that member's agent,
    /// never what the device's person reads: the person's viewer role sees every entry, the agent
    /// only the item shared with it.
    #[test]
    fn another_members_agent_reads_its_own_access_not_the_device_persons() {
        let (id, mut policy, _) = read_by_the_devices_person();
        policy.grants.push(Grant::new(
            "share:agent-b",
            tilo_action_policy::Grantee::agent("agent-b", OWNER),
            fs_protocol::file_action::node_scope(&id, "record:other"),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(OWNER),
        ));
        let listing = reading(
            &trip(policy),
            &opened_for(
                &id,
                tilo_actions::remote::Caller::local_agent("agent-b", OWNER),
            ),
            "files/folder~Trip",
        )
        .expect("the item shared with the member's agent reads");
        assert_eq!(entry_paths(&listing), ["Trip/other.md"]);
    }

    /// A reader the workspace lets read the tree's own records but not list it reads only the
    /// items shared with them, never the whole folder.
    #[test]
    fn a_reader_with_records_but_no_list_reads_only_their_items() {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        policy.grants.push(Grant::new(
            "records:read",
            tilo_action_policy::Grantee::person(ME),
            collab_types::document_node(
                &id,
                fs_protocol::tree::FILES_APP,
                &fs_protocol::tree::document_id(),
            ),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(OWNER),
        ));
        share(&mut policy, "record:notes");
        let [_, list, _] = tilo_workspace_service::files::access::nodes(&id);
        policy.grants.push(Grant::new(
            "listing:deny",
            tilo_action_policy::Grantee::person(ME),
            list,
            KindSet::READ,
            Answer::Deny,
            tilo_action_policy::Grantee::person(OWNER),
        ));
        let listing = reading(&trip(policy), &caller(&id), "files/folder~Trip")
            .expect("a reader of its own items reads the folder that holds them");
        assert_eq!(entry_paths(&listing), ["Trip/notes.md"]);
    }

    /// A grant on `node` of the workspace `policy` is about, naming [`ME`].
    fn rule(policy: &mut WorkspacePolicy, node: &str, kinds: KindSet, answer: Answer) {
        let id = format!("rule:{node}:{answer:?}");
        policy.grants.push(Grant::new(
            id,
            tilo_action_policy::Grantee::person(ME),
            fs_protocol::file_action::node_scope(&policy.workspace, node),
            kinds,
            answer,
            tilo_action_policy::Grantee::person(OWNER),
        ));
    }

    /// A shared folder with a folder inside it, and a file in each.
    fn trip_tree() -> Vec<(String, String, bool)> {
        vec![
            ("record:trip".into(), "Trip".into(), true),
            ("record:notes".into(), "Trip/notes.md".into(), false),
            ("record:private".into(), "Trip/private".into(), true),
            (
                "record:secret".into(),
                "Trip/private/secret.md".into(),
                false,
            ),
        ]
    }

    /// A Deny on a folder inside a folder shared with a person makes it missing to them: it is
    /// not listed, it does not read, and the mount does not reach it. The rest of the share still
    /// reads.
    #[test]
    fn a_denied_folder_under_a_shared_folder_is_missing() {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        share(&mut policy, "record:trip");
        rule(&mut policy, "record:private", KindSet::ALL, Answer::Deny);
        let folders = Folders::new(policy.clone(), trip_tree());
        let listing =
            reading(&folders, &caller(&id), "files/folder~Trip").expect("the share reads");
        assert_eq!(entry_paths(&listing), ["Trip/notes.md"], "{listing}");
        for denied in ["files/folder~Trip/private", "files/folder~Trip//private"] {
            assert!(
                reading(&folders, &caller(&id), denied).is_err(),
                "the denied folder does not read as {denied}"
            );
        }

        let mut workspace = Workspace::new(WorkspaceId::parse(&id).unwrap(), "Home");
        workspace.policy = policy;
        let trees = std::collections::BTreeMap::from([(id.clone(), trip_tree())]);
        let listed = access::list(std::slice::from_ref(&workspace), ME, None, &trees);
        let root =
            tilo_paths::workspace_tree(std::path::Path::new(access::WORKSPACE_FILES), &id).unwrap();
        let reached = |path: &str| {
            tilo_capabilities::decide_capability(
                &tilo_member_types::Acting::person(ME),
                &tilo_capabilities::ResourceRef::FsPath(
                    root.join(path).to_string_lossy().into_owned(),
                ),
                tilo_capabilities::Access::Read,
                &listed.authority.capabilities,
                None,
            ) == tilo_capabilities::CapDecision::Allow
        };
        assert!(reached("Trip/notes.md"), "the mount reaches the share");
        assert!(
            !reached("Trip/private"),
            "the mount does not reach the denied folder"
        );
        assert!(!reached("Trip/private/secret.md"), "nor what it holds");
    }

    /// A person the workspace banned reads nothing through a share of an item: the share answers
    /// to the same party every other read is decided by.
    #[test]
    fn a_banned_person_reads_nothing_through_a_share() {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        share(&mut policy, "record:trip");
        policy.grants.push(tilo_action_policy::roles::block_grant(
            &id,
            ME,
            tilo_action_policy::Grantee::person(OWNER),
        ));
        let banned = Folders::new(policy, trip_tree());
        let none = Folders::new(WorkspacePolicy::new(id.clone(), OWNER), trip_tree());
        assert_eq!(
            reading(&banned, &caller(&id), "files/folder~Trip").map(|_| ()),
            reading(&none, &caller(&id), "files/folder~Trip").map(|_| ()),
            "a banned person reads as one with no share"
        );
    }

    /// A member whose role is over the whole workspace, with a Deny on `Trip/private`.
    fn denied_private() -> WorkspacePolicy {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        policy.grants.push(Grant::new(
            "role:viewer",
            tilo_action_policy::Grantee::person(ME),
            tilo_action_policy::TreePath::workspace(id),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(OWNER),
        ));
        rule(&mut policy, "record:private", KindSet::ALL, Answer::Deny);
        policy
    }

    /// A folder's count and pages are of what shows to the reader alone: a denied folder in it is
    /// not counted, and no page comes back short for it.
    #[test]
    fn a_folders_count_and_pages_leave_out_what_is_denied() {
        let policy = denied_private();
        let id = policy.workspace.clone();
        let mut entries = trip_tree();
        entries.extend(
            (0..250).map(|at| (format!("record:n{at}"), format!("Trip/n{at:03}.md"), false)),
        );
        let folders = Folders::new(policy, entries);
        let listing = reading(&folders, &caller(&id), "files/folder~Trip").unwrap();
        assert_eq!(listing["total"], 251, "{}", listing["total"]);
        assert!(
            !entry_paths(&listing).contains(&"Trip/private".to_owned()),
            "the denied folder is listed"
        );
        assert_eq!(
            entry_paths(&listing).len(),
            tilo_fs::namespace::MOST_LISTED,
            "the first page is full"
        );
    }

    /// A folder a Deny keeps from the reader stays out of the trash once it is trashed: its name
    /// reads there no more than it did in the tree. What else the trash holds still reads.
    #[test]
    fn a_trashed_denied_folder_stays_out_of_the_trash() {
        let policy = denied_private();
        let id = policy.workspace.clone();
        let live: Vec<_> = (trip_tree().into_iter())
            .filter(|(node, ..)| node == "record:trip" || node == "record:notes")
            .collect();
        let trashed = vec![
            ("record:private".to_owned(), "Trip/private".to_owned(), true),
            ("record:old".to_owned(), "Trip/old.md".to_owned(), false),
        ];
        let folders = Folders::with_trash(policy, live, trashed);
        let listing = reading(&folders, &caller(&id), tree::TRASH_READING).unwrap();
        assert_eq!(entry_paths(&listing), ["Trip/old.md"], "{listing}");
        assert_eq!(listing["total"], 1);
    }

    /// An agent reads a folder by its own grants, and a Deny naming the agent keeps a folder from
    /// it though its person reads that folder: listed as missing, and not read when asked by
    /// name.
    #[test]
    fn a_deny_on_an_agent_keeps_a_folder_its_person_reads_from_it() {
        let mut policy = denied_private();
        policy.grants.retain(|grant| grant.answer == Answer::Allow);
        let id = policy.workspace.clone();
        let agent = tilo_action_policy::Grantee::agent("agent-a", ME);
        policy.grants.push(Grant::new(
            "agent:reads",
            agent.clone(),
            tilo_action_policy::TreePath::workspace(id.clone()),
            KindSet::READ,
            Answer::Allow,
            tilo_action_policy::Grantee::person(ME),
        ));
        policy.grants.push(Grant::new(
            "agent:not-private",
            agent,
            fs_protocol::file_action::node_scope(&id, "record:private"),
            KindSet::ALL,
            Answer::Deny,
            tilo_action_policy::Grantee::person(ME),
        ));
        let folders = Folders::new(policy, trip_tree());
        let as_agent = opened_for(
            &id,
            tilo_actions::remote::Caller::local_agent("agent-a", ME),
        );
        let listing = reading(&folders, &as_agent, "files/folder~Trip").unwrap();
        assert_eq!(entry_paths(&listing), ["Trip/notes.md"], "{listing}");
        assert!(reading(&folders, &as_agent, "files/folder~Trip/private").is_err());
        let own = reading(&folders, &caller(&id), "files/folder~Trip").unwrap();
        assert_eq!(entry_paths(&own), ["Trip/notes.md", "Trip/private"]);
    }

    /// A workspace whose viewer role is [`ME`]'s, with a Deny to them on the one file
    /// `Trip/secret.md`, and the tree holding it beside `Trip/notes.md`.
    fn role_member_denied_secret() -> (WorkspacePolicy, Vec<(String, String, bool)>) {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        policy
            .members
            .insert(ME.to_owned(), tilo_action_policy::Role::Viewer.into());
        policy = policy.with_current_roles();
        policy.grants.push(Grant::new(
            "deny:secret",
            tilo_action_policy::Grantee::person(ME),
            fs_protocol::file_action::node_scope(&id, "record:secret"),
            KindSet::ALL,
            tilo_action_policy::Answer::Deny,
            tilo_action_policy::Grantee::person(OWNER),
        ));
        let tree = vec![
            ("record:trip".into(), "Trip".into(), true),
            ("record:notes".into(), "Trip/notes.md".into(), false),
            ("record:secret".into(), "Trip/secret.md".into(), false),
        ];
        (policy, tree)
    }

    /// A member whose role lets them read the whole workspace, denied one file of it, finds that
    /// file missing from the folder: it is neither listed nor counted. The file beside it still
    /// reads.
    #[test]
    fn a_role_member_denied_one_file_finds_it_missing() {
        let (policy, tree) = role_member_denied_secret();
        let id = policy.workspace.clone();
        let folders = Folders::new(policy, tree);
        let listing =
            reading(&folders, &caller(&id), "files/folder~Trip").expect("the viewer reads Trip");
        assert_eq!(entry_paths(&listing), ["Trip/notes.md"], "{listing}");
        assert_eq!(listing["total"], 1, "{listing}");
    }

    /// The mount does not reach a file a Deny keeps from a member whose role lets them read the
    /// whole workspace, and still reaches the file beside it.
    #[test]
    fn a_role_member_denied_one_file_is_not_reached_by_the_mount() {
        let (policy, tree) = role_member_denied_secret();
        let id = policy.workspace.clone();
        let mut workspace = Workspace::new(WorkspaceId::parse(&id).unwrap(), "Home");
        workspace.policy = policy;
        let trees = std::collections::BTreeMap::from([(id.clone(), tree)]);
        let listed = access::list(std::slice::from_ref(&workspace), ME, None, &trees);
        let root =
            tilo_paths::workspace_tree(std::path::Path::new(access::WORKSPACE_FILES), &id).unwrap();
        let reached = |path: &str| {
            tilo_capabilities::decide_capability(
                &tilo_member_types::Acting::person(ME),
                &tilo_capabilities::ResourceRef::FsPath(
                    root.join(path).to_string_lossy().into_owned(),
                ),
                tilo_capabilities::Access::Read,
                &listed.authority.capabilities,
                None,
            ) == tilo_capabilities::CapDecision::Allow
        };
        assert!(
            reached("Trip/notes.md"),
            "the mount reaches the file beside it"
        );
        assert!(
            !reached("Trip/secret.md"),
            "the mount does not reach the denied file"
        );
    }

    /// The folder `resource` of one workspace a member was shared a file of, and the workspace.
    fn shared_folder() -> (Arc<dyn super::Folders>, String) {
        let id = WorkspaceId::new().to_string();
        let mut policy = WorkspacePolicy::new(id.clone(), OWNER);
        share(&mut policy, "record:notes");
        let folders = Folders::new(
            policy,
            vec![
                ("record:trip".into(), "Trip".into(), true),
                ("record:notes".into(), "Trip/notes.md".into(), false),
            ],
        );
        (Arc::new(folders), id)
    }

    /// The revision `readings` answers `caller` at for `resource` now.
    async fn revision(readings: &dyn PublishedResources, caller: &Caller, resource: &str) -> u64 {
        readings
            .snapshot(caller, resource)
            .await
            .unwrap()
            .unwrap()
            .0
    }

    /// The same open folder loses its entries when the tree becomes unavailable,
    /// then shows them again when the service publishes a new reading.
    #[tokio::test]
    async fn a_folder_watch_withdraws_entries_and_recovers() {
        let (id, _, folders) = read_by_the_devices_person();
        let folders = Arc::new(folders);
        let readings = published(&(folders.clone() as Arc<dyn super::Folders>));
        let (sink, mut events) = mpsc::unbounded_channel();
        let address = "files/folder~Trip";
        let watch = readings.watch(&caller(&id), address, sink).unwrap();
        for (index, online) in [true, false, true].into_iter().enumerate() {
            if index != 0 {
                folders.online.store(online, Ordering::Relaxed);
                folders
                    .writes
                    .send(ResourceWrite {
                        workspace: id.clone(),
                        app: FILES_APP.into(),
                        record: tree::chunk_document_id(0),
                        together: Arc::default(),
                    })
                    .unwrap();
            }
            let event = tokio::time::timeout(tilo_test_env::hang_bound(), events.recv())
                .await
                .unwrap()
                .unwrap();
            let runtime_collab::wire::Event::Reading {
                resource,
                reading: Some(bytes),
                ..
            } = event
            else {
                panic!("expected a published folder reading");
            };
            assert_eq!(resource, address);
            let held: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(held["folder"], "Trip");
            if online {
                assert_eq!(entry_paths(&held), ["Trip/notes.md", "Trip/other.md"]);
            } else {
                assert_eq!(
                    held,
                    serde_json::json!({"folder":"Trip", "error":crate::i18n::t("files-not-served")})
                );
            }
        }
        readings.unwatch(watch);
    }

    /// The revision the first reading a watch over `resource` delivers carries.
    async fn first_watch(
        readings: &dyn PublishedResources,
        caller: &Caller,
        resource: &str,
    ) -> u64 {
        let (sink, mut events) = mpsc::unbounded_channel();
        let watch = readings.watch(caller, resource, sink).unwrap();
        let event = tokio::time::timeout(tilo_test_env::hang_bound(), events.recv())
            .await
            .unwrap()
            .unwrap();
        readings.unwatch(watch);
        let runtime_collab::wire::Event::Reading { revision, .. } = event else {
            panic!("a watch takes readings");
        };
        revision
    }

    /// The revision names the folder's content, not how many readings went by: another
    /// workspace's refused caller watching three times leaves this reader's revision where it
    /// was.
    #[tokio::test]
    async fn a_callers_revision_does_not_count_anothers_readings() {
        let (folders, id) = shared_folder();
        let readings = published(&folders);
        let mine = caller(&id);
        let first = revision(&*readings, &mine, "files/folder~Trip").await;
        let elsewhere = caller(&WorkspaceId::new().to_string());
        for _ in 0..3 {
            first_watch(&*readings, &elsewhere, "files/folder~Trip").await;
        }
        assert_eq!(
            first,
            revision(&*readings, &mine, "files/folder~Trip").await
        );
    }

    /// Two watches opened in a row over a folder unchanged between them begin at one revision,
    /// and a snapshot reads that revision too.
    #[tokio::test]
    async fn two_watches_of_unchanged_content_begin_at_the_same_revision() {
        let (folders, id) = shared_folder();
        let readings = published(&folders);
        let mine = caller(&id);
        let one = first_watch(&*readings, &mine, "files/folder~Trip").await;
        assert_eq!(
            one,
            first_watch(&*readings, &mine, "files/folder~Trip").await
        );
        assert_eq!(one, revision(&*readings, &mine, "files/folder~Trip").await);
    }
}
