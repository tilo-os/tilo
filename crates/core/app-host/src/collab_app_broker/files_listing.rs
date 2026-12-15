//! A workspace's folder as its listing offers it: the folder itself, and each file and folder in
//! it by its path, with Files' `read-text` on a file and its `list` on a folder.
//!
//! What a workspace holds is listed by one catalogue, and an agent or a key finds its way around
//! the workspace by it. The folder is Files (`app.so.tilo.file-explorer`), offered beside its
//! `open` with its `list`, and the rows beneath it are its files ([`file_resource`]) and folders
//! ([`folder_resource`]), read from the tree a `files#open` puts files into
//! ([`crate::services::FilesTreePuts::entries`]). The workspace's own folder lists its
//! whole tree by paths; a folder inside it lists what it holds directly, so a listing goes into a
//! folder the way a person does.
//!
//! What a row offers is answered here too: its `list` and `read-text` read the tree this device
//! holds ([`crate::services::FilesTreePuts::read`]), the folder or file named by the row's
//! own resource, so a caller going through the listing calls what a row offers as it is.

use std::sync::Arc;

use serde_json::{Map, Value};

use fs_protocol::tree::{
    FILES_APP, FOLDER_KIND, LIST, READ_TEXT, file_of_resource, file_resource, folder_of_resource,
    folder_resource,
};
use tilo_action_policy::{Answer, Context, MemberAccess};
use tilo_action_types::ActionKind;
use tilo_actions::remote::{
    APPLICATION_RESOURCE_KIND, APPLICATION_RESOURCE_PREFIX, ActionCallError, Caller, CataloguePage,
    CatalogueQuery, CatalogueRow, InvokeArgument, InvokeRequest, Pending, pending,
    provider_workspace,
};
use tilo_actions::{
    ActionAddress, ActionDescriptor, ActionFailure, ActionOutput, ActionParam, InvocationUpdate,
    ParamType,
};
use tilo_desktop_model::Workspace;
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_records::search::FOUND_FILE;
use tilo_workspace_service::files::access;

use super::action_provider::refusal;
use super::host_action_admission::HostActionAdmission;
use super::{AppBrokerState, BrokerActor, InvocationCaller};

/// The resource the workspace's folder is listed as: the Files app's.
fn folder_root() -> String {
    format!("{APPLICATION_RESOURCE_PREFIX}{FILES_APP}")
}

/// Whether `actor` may read what Files keeps in `workspace` now: the tree's own records.
pub(super) fn may_read_tree(workspace: &Workspace, actor: &BrokerActor, now: u64) -> bool {
    let records = collab_types::document_node(
        &workspace.id().to_string(),
        FILES_APP,
        &fs_protocol::tree::document_id(),
    );
    actor.answer_in(workspace, &records, ActionKind::Read, now) == Answer::Allow
}

/// Whether `actor` may read some of what Files keeps in `workspace` now: the tree's records, or
/// an item of it a rule naming them lets them into. Which items, the tree itself answers
/// ([`with_reach`]).
fn may_read_some(workspace: &Workspace, actor: &BrokerActor, now: u64) -> bool {
    may_read_tree(workspace, actor, now)
        || actor.with_authority_in(workspace, |authority| {
            access::names_items(authority.ruled_nodes(&Context::at_secs(now)))
        })
}

/// What `access` reaches of `workspace`'s tree at `now` (seconds), handed to `answer`: the one
/// decision on each item ([`access::TreeReach`]). The tree is read only where an item holds a
/// rule for whoever acts; one that cannot be read answers nothing, rather than what a rule on it
/// would have kept back.
///
/// # Errors
/// The tree could not be read, in words a person reads.
pub(super) fn with_reach<R>(
    puts: &dyn crate::services::FilesTreePuts,
    (workspace, access, now): (WorkspaceId, &MemberAccess, u64),
    answer: impl FnOnce(&access::TreeReach<'_>) -> R,
) -> Result<R, String> {
    let authority = access.authority();
    let context = Context::at_secs(now);
    let items: Vec<(String, String, bool)> = if access::names_items(authority.ruled_nodes(&context))
    {
        (puts.entries(workspace, "", true)?.into_iter())
            .map(|entry| (entry.id, entry.path, entry.folder))
            .collect()
    } else {
        Vec::new()
    };
    let id = workspace.to_string();
    let tree = access::TreeIndex::new(&id, &items);
    Ok(answer(&access::TreeReach::of_authority(
        &authority, &tree, &context,
    )))
}

/// A read of the workspace's tree, as a row offers it: `action` on `resource`.
fn read(resource: String, kind: &str, label: &str, action: &str) -> ActionDescriptor {
    let (action_label, description, params) = if action == LIST {
        (
            "List",
            "What a folder of the workspace holds, by its path; the workspace's own when none \
             is named.",
            vec![
                ActionParam::optional("folder", ParamType::Text, "The folder's path"),
                ActionParam::optional("from", ParamType::Integer, "Where the page starts"),
            ],
        )
    } else {
        (
            "Read text",
            "What the file says, a page of text at a time.",
            vec![ActionParam::optional(
                "from",
                ParamType::Integer,
                "The character the page starts at",
            )],
        )
    };
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress {
            resource,
            action: action.to_owned(),
        },
        resource_kind: kind.to_owned(),
        resource_label: label.to_owned(),
        action_label: action_label.to_owned(),
        keywords: Vec::new(),
        icon: None,
        description: Some(description.to_owned()),
        locus: tilo_actions::ExecutionLocus::ServerPreferred,
        kind: tilo_actions::OperationKind::Effect,
        contract: tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Read,
            confirmation: tilo_actions::ConfirmationPolicy::None,
            // A folder's entries and a file's text are what the workspace's own records hold:
            // a caller's read of the row takes this as its read. A name and what a file says are
            // whoever wrote them's words, which reach a model labelled as content from outside.
            tags: vec![
                tilo_actions::DOCUMENT_READ_TAG.to_owned(),
                tilo_actions::UNTRUSTED_CONTENT_TAG.to_owned(),
            ],
            result: tilo_actions::ResultSpec::Json {
                schema: serde_json::json!({"type": "object"}),
            },
            ..tilo_actions::ActionContract::default()
        },
        params,
        input: tilo_actions::InputSpec::None,
        view: None,
    }
}

/// The row the workspace's folder is listed by at the top of the workspace, offered as
/// `provider`: Files with its `list`, holding the files beneath it.
pub(super) fn folder_row(provider: &str) -> CatalogueRow {
    let mut row = CatalogueRow::for_action(
        provider.to_owned(),
        FILES_APP,
        read(folder_root(), APPLICATION_RESOURCE_KIND, "Files", LIST),
    );
    row.has_children = true;
    row
}

/// The folder of the workspace's tree `query` asks what it holds: `""` for the workspace's own
/// folder, a folder's path for one inside it, and whether every entry beneath is listed.
fn listed_folder(query: &CatalogueQuery) -> Option<(String, bool)> {
    let parent = query.parent_resource.as_deref()?;
    if parent == folder_root() {
        return Some((String::new(), true));
    }
    folder_of_resource(parent).map(|folder| (folder.to_owned(), false))
}

/// The rows of `entries`, the folder `folder` lists, offered as `provider` beneath `parent`.
fn entry_rows(
    provider: &str,
    parent: &str,
    folder: &str,
    entries: Vec<crate::services::FilesEntry>,
) -> Vec<CatalogueRow> {
    entries
        .into_iter()
        .map(|entry| {
            // The workspace's whole tree is listed by paths, and a folder it goes into by the
            // names that folder shows.
            let label = if folder.is_empty() {
                entry.path.as_str()
            } else {
                entry
                    .path
                    .rsplit_once('/')
                    .map_or(entry.path.as_str(), |(_, leaf)| leaf)
            };
            let mut row = if entry.folder {
                let mut row = CatalogueRow::for_action(
                    provider.to_owned(),
                    FILES_APP,
                    read(folder_resource(&entry.path), FOLDER_KIND, label, LIST),
                );
                row.has_children = true;
                row
            } else {
                CatalogueRow::for_action(
                    provider.to_owned(),
                    FILES_APP,
                    read(file_resource(&entry.path), FOUND_FILE, label, READ_TEXT),
                )
            };
            parent.clone_into(&mut row.parent_resource);
            row
        })
        .collect()
}

/// The revision a page of `rows` is cut from: what the folder holds, so a cursor read before a
/// file came or went starts again.
fn revision_of(rows: &[CatalogueRow]) -> String {
    let mut hasher = blake3::Hasher::new();
    for row in rows {
        hasher.update(row.resource.id.as_bytes());
        hasher.update(b"\0");
    }
    hasher.finalize().to_hex().to_string()
}

impl AppBrokerState {
    /// The page of the workspace's folder `query` asks for, for `caller`: what a folder of the
    /// workspace's tree holds. `None` for a query that asks for no folder of the tree; an empty
    /// page for a file, which holds nothing listed, and for a caller who may not read what Files
    /// keeps in the workspace.
    pub(super) fn files_page(
        &self,
        caller: &Caller,
        query: &CatalogueQuery,
    ) -> Option<Pending<Result<CataloguePage, ActionCallError>>> {
        let provider = query.provider.as_deref()?;
        let workspace = provider_workspace(provider)?;
        let parent = query.parent_resource.as_deref()?;
        if file_of_resource(parent).is_some() {
            return Some(Pending::ready(Ok(CataloguePage::from_rows(
                String::new(),
                Vec::new(),
                query,
            ))));
        }
        let (folder, below) = listed_folder(query)?;
        let Some(puts) = self.services.files_open.clone() else {
            return Some(Pending::ready(Err(ActionCallError::Unavailable {
                reason: "the workspace's folder is not served on this host".into(),
            })));
        };
        let Some((access, now)) = self
            .decide_for(caller, workspace, |workspace, actor, now| {
                may_read_some(workspace, actor, now).then(|| (actor.access_in(workspace), now))
            })
            .flatten()
        else {
            return Some(Pending::ready(Ok(CataloguePage::from_rows(
                String::new(),
                Vec::new(),
                query,
            ))));
        };
        let Some(id) = WorkspaceId::parse(workspace) else {
            return Some(Pending::ready(Err(ActionCallError::UnknownAction)));
        };
        let (completer, page) = pending();
        let (provider, parent, query) = (provider.to_owned(), parent.to_owned(), query.clone());
        // The tree is read on a thread of its own, as a put changes it: its read waits for the
        // workspace's records, which this device's runtime serves meanwhile.
        std::thread::spawn(move || {
            let answer = with_reach(&*puts, (id, &access, now), |reach| {
                // A folder kept from the caller is listed exactly as one that is not there, and
                // an item kept from them is not among what a folder holds.
                if !folder.is_empty() && !reach.shows(&folder) {
                    return Err(format!("the workspace has no folder {folder:?}"));
                }
                let mut entries = puts.entries(id, &folder, below)?;
                entries.retain(|entry| reach.shows(&entry.path));
                let rows = entry_rows(&provider, &parent, &folder, entries);
                Ok(CataloguePage::from_rows(revision_of(&rows), rows, &query))
            })
            .and_then(|answer| answer)
            .map_err(|reason| ActionCallError::Unavailable { reason });
            completer.complete(answer);
        });
        Some(page)
    }
}

/// Files' read `action` of the workspace's folder with `arguments`, as `reach` lets it: a folder
/// or file kept from the caller reads exactly as one that is not there, and what a folder holds
/// is listed without what is kept from them.
///
/// # Errors
/// As [`crate::services::FilesTreePuts::read`], and a path kept from the caller as one that is not
/// there.
fn read_reached(
    puts: &dyn crate::services::FilesTreePuts,
    id: WorkspaceId,
    reach: &access::TreeReach<'_>,
    action: &str,
    arguments: &Map<String, Value>,
) -> Result<Value, String> {
    let named = |key| {
        arguments
            .get(key)
            .and_then(Value::as_str)
            .map(|path| path.trim().trim_matches('/'))
            .filter(|path| !path.is_empty())
    };
    if action == LIST {
        if let Some(folder) = named("folder")
            && !reach.shows(folder)
        {
            return Err(format!("the workspace has no folder {folder:?}"));
        }
    } else if let Some(file) = named("file")
        && reach.access(file).is_none()
    {
        return Err(format!("the workspace has no {file:?}"));
    }
    let mut read = puts.read(id, action, arguments)?;
    if action == LIST {
        reach.retain_entries(&mut read);
    }
    Ok(read)
}

/// The rows a broker that keeps `puts` adds to the top of `workspace`'s listing for `actor`.
pub(super) fn top_rows(
    puts: Option<&Arc<dyn crate::services::FilesTreePuts>>,
    (workspace, actor, now): (&Workspace, &BrokerActor, u64),
    provider: &str,
) -> Option<CatalogueRow> {
    (puts.is_some() && may_read_tree(workspace, actor, now)).then(|| folder_row(provider))
}

/// The read of the workspace's folder `action` on `resource` is, as a row offers it: the
/// descriptor it is admitted under, and the path the resource names, which a file's `read-text`
/// reads and a folder's `list` lists. `None` for a resource that is no folder or file of it.
fn read_target(resource: &str, action: &str) -> Option<(ActionDescriptor, Option<String>)> {
    if resource == folder_root() {
        let descriptor = read(folder_root(), APPLICATION_RESOURCE_KIND, "Files", action);
        return Some((descriptor, None));
    }
    let (kind, path) = match (file_of_resource(resource), folder_of_resource(resource)) {
        (Some(path), _) => (FOUND_FILE, path),
        (None, Some(path)) => (FOLDER_KIND, path),
        (None, None) => return None,
    };
    let label = path.rsplit_once('/').map_or(path, |(_, leaf)| leaf);
    let descriptor = read(resource.to_owned(), kind, label, action);
    Some((descriptor, Some(path.to_owned())))
}

/// The arguments `request` carries, with the path its resource names under `name`: what a row
/// offers names its folder or file itself, and its call needs no path besides.
fn read_arguments(
    request: &InvokeRequest,
    named: Option<String>,
    name: &str,
) -> Map<String, Value> {
    let mut arguments = match &request.argument {
        InvokeArgument::Json(arguments) => arguments.clone(),
        InvokeArgument::None | InvokeArgument::Text(_) => Map::new(),
    };
    if let Some(path) = named {
        arguments.insert(name.to_owned(), Value::String(path));
    }
    arguments
}

impl AppBrokerState {
    /// Whether `caller`, decided as `actor`, may read the content `arguments` names by its address
    /// in `workspace` now (its whole answer is [`tilo_resource_store::content::may_read_content`]):
    /// only where they may read a resource of this workspace that names it, decided as their read
    /// of that resource is, its readers and then its app's rules. The workspace's index of what
    /// its resources name answers which those are; nothing reads every content.
    fn reads_content(
        &self,
        (caller, origin): (&Caller, Option<&InvocationCaller>),
        (workspace, actor, now): (&Workspace, &BrokerActor, u64),
        arguments: &Map<String, Value>,
    ) -> bool {
        let Some(address) = arguments.get("content").and_then(Value::as_str) else {
            return false;
        };
        let (Some(puts), Some(id)) = (
            self.services.files_open.clone(),
            WorkspaceId::parse(&workspace.id().to_string()),
        ) else {
            return false;
        };
        let reader = tilo_workspace_service::workspaces::person_reading(caller);
        let asked = self.asked_from(caller, origin);
        let naming = |address: &str, reads: &mut (dyn FnMut(&str, &str, &str) -> bool + Send)| {
            // The index is read on a thread of its own, as the folder's reads are: it waits for
            // the workspace's records, which this device's runtime serves meanwhile.
            std::thread::scope(|scope| {
                scope
                    .spawn(|| puts.reads_named_content(id, &reader, address, asked, reads))
                    .join()
                    .unwrap_or_default()
            })
        };
        tilo_resource_store::content::may_read_content(address, naming, |app, kind, id| {
            let node = tilo_actions::resource_node(&workspace.policy.node(), app, kind, id);
            actor.answer_in(workspace, &node, ActionKind::Read, now) == Answer::Allow
        })
    }

    /// Where `caller`'s read is asked from: another device when its call came over that device's
    /// link, or when it is part of an invocation (`origin`) asked from another device (an app's
    /// action, an agent's run or an automation that a call from there started, reading with its
    /// own caller here), else this one. A device that does not know its own key counts every
    /// device an invocation names as another.
    fn asked_from(
        &self,
        caller: &Caller,
        origin: Option<&InvocationCaller>,
    ) -> tilo_workspace_service::workspaces::Asked {
        let here = self
            .certificate_authority
            .get()
            .and_then(|authority| authority.device());
        let started_elsewhere = origin
            .and_then(InvocationCaller::certificate)
            .is_some_and(|certificate| Some(certificate.device_public_key) != here);
        if started_elsewhere {
            tilo_workspace_service::workspaces::Asked::FromAnotherDevice
        } else {
            tilo_workspace_service::workspaces::Asked::by(caller)
        }
    }

    /// Whether the message `caller`'s turn answers carries the content `arguments` names, as a
    /// file its sender could read when they sent it. Sending a file to an agent shares it: the
    /// one version the message names, by its content hash, never the path it was at or what
    /// stands beside it, and only while the turn it started goes. The message is read from the
    /// workspace's own record of it, named by the turn this host admitted the agent's call in,
    /// so nothing the turn asks with widens it; the agent holds no grant on the folder itself.
    fn turn_carries(
        &self,
        caller: &Caller,
        workspace: &Workspace,
        arguments: &Map<String, Value>,
        now: u64,
    ) -> bool {
        // A turn's calls run under its own execution, which ends with the turn.
        let Some(turn) = caller
            .turn()
            .filter(|_| caller.execution_id().is_some() && caller.execution_is_live())
        else {
            return false;
        };
        let Some(hash) = arguments
            .get("content")
            .and_then(Value::as_str)
            .and_then(|address| tilo_actions::content_hash(address.trim()))
        else {
            return false;
        };
        let (Some(puts), Some(id)) = (
            self.services.files_open.clone(),
            WorkspaceId::parse(&workspace.id().to_string()),
        ) else {
            return false;
        };
        let (turn, hash) = (turn.clone(), hash.to_owned());
        // The record is read on a thread of its own, as the folder's reads are: it waits for the
        // workspace's records, which this device's runtime serves meanwhile.
        let Some(sent) = std::thread::spawn(move || puts.sent_carrying(id, &turn, &hash))
            .join()
            .ok()
            .flatten()
        else {
            return false;
        };
        let Ok(sender) = tilo_member_types::PersonId::parse(&sent.by) else {
            return false;
        };
        // Decided as the sender stood when they sent it, as their send recorded the time, never
        // later than now. A message that names no readable time shares nothing: what its sender
        // may read now says nothing of what they could read then.
        let sent_at = match sent.at.parse::<jiff::Timestamp>() {
            Ok(at) => match u64::try_from(at.as_second()) {
                Ok(at) => at.min(now),
                Err(_) => return false,
            },
            Err(error) => {
                tracing::warn!(
                    %error,
                    "a turn's read of the file its message sent was refused: the message names no readable time it was sent at"
                );
                return false;
            }
        };
        // What a message carries may be any content the workspace keeps, not only a file of its
        // folder: its sender shares it only where they could read the whole workspace.
        BrokerActor::person(sender).answer_in(
            workspace,
            &workspace.policy.node(),
            ActionKind::Read,
            sent_at,
        ) == Answer::Allow
    }

    /// Files' `list` or `read-text` of the workspace's folder, as its listing offers them: read
    /// from the tree this device holds and answered as the call's output. `None` when the target
    /// is another action, or no folder or file of the workspace.
    ///
    /// # Errors
    /// A caller naming no workspace, one the workspace does not let read its files (or, for
    /// content named by its address, any resource of it that names that content, unless the
    /// message its turn answers carries it), an admission that fails, or a host that serves no
    /// folder.
    pub(super) fn start_files_read(
        self: &Arc<Self>,
        caller: &Caller,
        origin: Option<&InvocationCaller>,
        request: &InvokeRequest,
        (workspace, policy, now): (&Workspace, &BrokerActor, u64),
    ) -> Result<Option<u64>, ActionCallError> {
        let address = &request.target.address;
        let action = address.action.as_str();
        if action != LIST && action != READ_TEXT {
            return Ok(None);
        }
        let Some((descriptor, named)) = read_target(&address.resource, action) else {
            return Ok(None);
        };
        let workspace_id = workspace.id().to_string();
        if caller.workspace() != Some(workspace_id.as_str()) {
            tracing::warn!(
                "reading a workspace's files was refused: the caller names no such workspace"
            );
            return Err(ActionCallError::UnknownAction);
        }
        // The workspace's folder answers no revision of its own: a row is what its tree holds
        // now, and a listing carries the revision of the page it answered. A caller naming one
        // is naming a directory that has moved on, and is refused as a stale revision, as any
        // host refuses one.
        if request.revision.is_some() {
            return Err(ActionCallError::StaleRevision);
        }
        let arguments = read_arguments(
            request,
            named,
            if action == LIST { "folder" } else { "file" },
        );
        // Content is read by its address by whoever may read a resource of the workspace that
        // names it; a file or folder of the tree by whoever may read what Files keeps in it.
        let allowed = if action == READ_TEXT && arguments.contains_key("content") {
            self.reads_content((caller, origin), (workspace, policy, now), &arguments)
                || self.turn_carries(caller, workspace, &arguments, now)
        } else {
            may_read_some(workspace, policy, now)
        };
        if !allowed {
            return Err(ActionCallError::NotPermitted);
        }
        let puts =
            self.services.files_open.clone().ok_or_else(|| {
                refusal("the workspace's folder is not served on this host".into())
            })?;
        let Some(id) = WorkspaceId::parse(&workspace_id) else {
            return Err(ActionCallError::UnknownAction);
        };
        let admitted = self.admit_host_action(
            caller,
            origin,
            HostActionAdmission {
                workspace: &workspace_id,
                app_id: FILES_APP,
                descriptor: &descriptor,
                request,
            },
        )?;
        let call = admitted.id;
        let state = Arc::clone(self);
        let action = action.to_owned();
        let access = policy.access_in(workspace);
        // Content named by its address is read by whoever may read a resource naming it; a file
        // or folder of the tree as the one decision on it answers.
        let by_path = !arguments.contains_key("content");
        // The tree is read on a thread of its own, as a listing of it is: its read waits for the
        // workspace's records, which this device's runtime serves meanwhile.
        std::thread::spawn(move || {
            let read = if by_path {
                with_reach(&*puts, (id, &access, now), |reach| {
                    read_reached(&*puts, id, reach, &action, &arguments)
                })
                .and_then(|read| read)
            } else {
                puts.read(id, &action, &arguments)
            };
            let update = match read {
                Ok(value) => InvocationUpdate::Succeeded {
                    invocation: admitted.invocation,
                    output: ActionOutput {
                        value: Some(value),
                        resources: Vec::new(),
                    },
                },
                // What the folder answered instead is the call's own answer, in words its caller
                // reads.
                Err(reason) => InvocationUpdate::Failed {
                    invocation: admitted.invocation,
                    error: ActionFailure {
                        code: "files_read_failed".into(),
                        message: reason,
                        details: None,
                        retryable: false,
                    },
                },
            };
            if let Err(error) = state.complete_host_action(&admitted, update) {
                tracing::warn!(?error, "a read of the workspace's folder was not answered");
            }
        });
        Ok(Some(call))
    }
}

#[cfg(test)]
#[path = "files_listing_tests.rs"]
mod tests;
