//! The workspace's own folder, as this device serves it: a file put into it, and Files' verbs on
//! it by paths in it ([`device_files`](tilo_action_services::device_files)).
//!
//! This device holds the tree, so it puts the file through the one writer every change of the
//! tree goes through ([`OpenedFiles`]) and carries a verb out as the tree's own verbs it changes.
//! The dispatch admits the call under the workspace's grants for the application that asks; the
//! provider checks the tree's records and each verb again, when the content was read and the tree
//! is about to be touched. An agent asks under a key its person's root certified for it, and one
//! that names none is refused before anything is written.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fs_protocol::tree::{self, FILES_APP};
use serde_json::{Map, Value};
use tilo_action_policy::{Answer, Context, Item, TreePath};
use tilo_action_services::device_files as wire;
use tilo_action_types::ActionKind;
use tilo_actions::remote::admitted::top_level;
use tilo_actions::remote::{
    Admits, Admitted, Caller, InvokeArgument, InvokeRequest, Outcome, Pending,
};
use tilo_actions::{ActionAddress, ActionDescriptor, ActionOutput, InputSpec, OperationKind};
use tilo_app_host::services::FilesTreePuts;
use tilo_broker_core::services::{FilesItems, FilesPutCall, KEYLESS_AGENT};
use tilo_desktop_model::Workspace;
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::files::OpenedFiles;

use super::workspaces::ServiceWorkspaces;

/// The longest id the host keeps, as the API bounds the one it reads.
const MAX_INVOCATION_ID: usize = 96;

/// What a put is told where a rule keeps the caller from writing a folder it goes into.
const PUT_KEPT_OUT: &str = "files-put-kept-out";
/// What a verb is told where a rule keeps the caller from writing an item it changes.
const CHANGE_KEPT_OUT: &str = "files-change-kept-out";
/// What a call that may change any item is told where a rule keeps the caller from changing one.
const ANY_KEPT_OUT: &str = "files-change-any-kept-out";
/// What a verb is told where it would take along an item a rule keeps the caller from: one put
/// in the trash or deleted with the folder around it.
const TAKEN_KEPT_OUT: &str = "files-taken-kept-out";

/// What decides a call on the workspace's folder.
pub(crate) trait Folders: Send + Sync {
    /// The workspace `id` as this device holds it now, `None` while it does not.
    fn workspace(&self, id: &str) -> Option<Workspace>;
    /// The policy clock's time, in Unix seconds.
    fn now(&self) -> u64;
    /// What puts files into a workspace's tree, where this device keeps one.
    fn puts(&self) -> Option<Arc<dyn FilesTreePuts>>;
    /// The writes the workspaces this device holds take, as they are taken: what a reading of a
    /// folder follows to be made again when the tree changes.
    fn writes(
        &self,
    ) -> tokio::sync::broadcast::Receiver<tilo_workspace_service::workspaces::ResourceWrite>;
    /// The person this device acts for, by the id the workspaces name them by (hex): whose reads
    /// a view at a window of theirs is.
    fn person(&self) -> String;
}

impl Folders for ServiceWorkspaces {
    fn workspace(&self, id: &str) -> Option<Workspace> {
        ServiceWorkspaces::workspace(self, WorkspaceId::parse(id)?)
    }

    fn now(&self) -> u64 {
        tilo_clock::unix_now()
    }

    fn puts(&self) -> Option<Arc<dyn FilesTreePuts>> {
        self.content_shelf().map(|shelf| {
            Arc::new(OpenedFiles::new(self.copies().clone(), shelf)) as Arc<dyn FilesTreePuts>
        })
    }

    fn writes(
        &self,
    ) -> tokio::sync::broadcast::Receiver<tilo_workspace_service::workspaces::ResourceWrite> {
        self.copies().document_writes()
    }

    fn person(&self) -> String {
        hex::encode(self.copies().device_person())
    }
}

/// The workspace's own folder, on this device.
#[derive(Clone)]
pub(crate) struct LocalFiles {
    folders: Arc<dyn Folders>,
}

impl LocalFiles {
    pub(crate) fn new(folders: Arc<dyn Folders>) -> Self {
        Self { folders }
    }

    /// Take the folder's calls from now on: the workspace's folder is answered wherever the tree
    /// it changes is kept, so a put from a page, an agent, a command or another device of the
    /// workspace reaches the device that holds it, decided by the workspace's grants for Files
    /// in each case. A device that keeps no tree for the workspace refuses with that said, and
    /// the folder's reads stay the workspace's listing.
    pub(crate) fn register(
        self: &Arc<Self>,
        providers: &tilo_workspace_service::workspaces::providers::Providers,
    ) {
        use tilo_workspace_service::workspaces::providers::Reach;
        let answers: Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync> =
            Arc::new(self.clone());
        providers.provide(
            tilo_actions::remote::DEVICE_FILES_PROVIDER,
            wire::APP,
            Reach::Devices,
            answers,
        );
    }

    fn descriptor(action: &str) -> ActionDescriptor {
        let params = if action == wire::OPEN {
            vec![
                tilo_actions::ActionParam::optional(
                    wire::CONTENT,
                    tilo_actions::ParamType::Object,
                    "The file's content: bytes, text, or content the workspace keeps",
                ),
                tilo_actions::ActionParam::optional(
                    wire::FILES,
                    tilo_actions::ParamType::Array,
                    "Many files at once, each with its content and name",
                ),
                tilo_actions::ActionParam::optional(
                    wire::NAME,
                    tilo_actions::ParamType::Text,
                    "The name the file is",
                ),
                tilo_actions::ActionParam::optional(
                    wire::DIR,
                    tilo_actions::ParamType::Text,
                    "The folder of the workspace the file goes under",
                ),
            ]
        } else {
            Self::change_params(action)
        };
        let label = crate::i18n::t(&format!("device-files-{action}"));
        let description = if action == wire::OPEN {
            "Put a file, or files, into the workspace's own folder"
        } else if action == tree::WRITE_FILE {
            "Write a file, creating missing folders. Supply exactly one of text or content."
        } else {
            "Change the workspace's own folder by a path in it"
        };
        ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: ActionAddress::new(wire::FOLDER, action),
            resource_kind: wire::FOLDER.into(),
            resource_label: "Files".into(),
            action_label: label,
            keywords: Vec::new(),
            icon: None,
            description: Some(description.into()),
            locus: tilo_actions::ExecutionLocus::default(),
            kind: OperationKind::Effect,
            contract: tilo_actions::ActionContract {
                execution: tilo_actions::ExecutionMode::Background { cancellable: false },
                result: tilo_actions::ResultSpec::Json {
                    schema: serde_json::json!({"type": "object"}),
                },
                ..tilo_actions::ActionContract::default()
            },
            input: InputSpec::None,
            params,
            view: None,
        }
    }

    /// The path arguments of the workspace tree's changes. An omitted folder is the root.
    fn change_params(action: &str) -> Vec<tilo_actions::ActionParam> {
        use tilo_actions::{
            ActionParam as Param,
            ParamType::{Array, Boolean, Text},
        };
        let folder = Param::optional("folder", Text, "Folder path from the workspace root");
        let name = Param::required("name", Text, "New name within the folder");
        let entry = Param::required("entry", Text, "Name of the entry in the folder");
        let entries = Param::required("entries", Array, "Entry names or paths in the folder");
        let to = Param::required("to", Text, "Destination folder path");
        match action {
            tree::WRITE_FILE => vec![
                folder,
                name,
                Param::optional(
                    "text",
                    Text,
                    "File text up to 256 KiB, unless content is given",
                ),
                Param::optional("content", Text, "A tilo.content: reference instead of text"),
                Param::optional(
                    "replace",
                    Boolean,
                    "Replace an existing file. Defaults to false.",
                ),
            ],
            "new-folder" => vec![Param::optional("parent", Text, "Parent folder path"), name],
            "rename" => vec![folder, entry, name],
            "move" | "copy-into" => {
                let mut params = vec![
                    Param::optional("from", Text, "Source folder path"),
                    entries,
                    to,
                ];
                if action == "move" {
                    params.push(Param::optional(
                        "create",
                        Boolean,
                        "Create missing destination folders. Defaults to true.",
                    ));
                }
                params
            }
            "trash" => vec![folder, entries],
            "restore" => vec![Param::required("entries", Array, "Trash entry IDs")],
            "purge" => vec![
                Param::optional(
                    "entries",
                    Array,
                    "Trash entry IDs, required unless all is true",
                ),
                Param::optional("all", Boolean, "Permanently delete all trash entries"),
            ],
            "compress" => vec![
                folder,
                entries,
                Param::required("name", Text, "Archive name ending in .zip or .tar.zst"),
            ],
            "extract" => vec![folder, entry, to],
            tree::UNDO => vec![
                Param::optional(
                    "step",
                    Text,
                    "History step to undo, unless invocation is given",
                ),
                Param::optional("invocation", Text, "Call to undo instead of a history step"),
            ],
            _ => Vec::new(),
        }
    }

    fn arguments(request: &InvokeRequest) -> Map<String, Value> {
        match &request.argument {
            InvokeArgument::None => Map::new(),
            InvokeArgument::Text(text) => {
                let mut arguments = Map::new();
                arguments.insert(tilo_actions::PROMPTED_PARAM.into(), text.clone().into());
                arguments
            }
            InvokeArgument::Json(arguments) => arguments.clone(),
        }
    }

    /// Whether `caller` may change the files of `workspace` now as the tree's `file_verbs`.
    fn may_change_tree(
        workspace: &Workspace,
        caller: &Caller,
        now: u64,
        file_verbs: &[&str],
    ) -> bool {
        let id = workspace.id().to_string();
        let actor = tilo_broker_core::BrokerActor::for_caller(caller);
        let allows =
            |node: &TreePath, kind| actor.answer_in(workspace, node, kind, now) == Answer::Allow;
        let records = collab_types::document_node(&id, FILES_APP, &tree::document_id());
        if !allows(&records, ActionKind::Read) || !allows(&records, ActionKind::Undoable) {
            return false;
        }
        file_verbs.iter().all(|verb| {
            let node =
                TreePath::workspace(&id).joined(&fs_protocol::file_action::verb_node(None, verb));
            allows(&node, ActionKind::Undoable)
        })
    }

    /// Whether `caller` may write `items` of `workspace` now as the tree's `file_verbs`: each
    /// item by its node, then each folder's above it, nearest first, decided by the one rule on
    /// an item ([`tilo_action_policy::item`]), so a Deny on writing a folder holds off what goes
    /// into it. `None` names no items: refused while a Deny keeps the caller from writing any.
    pub(super) fn may_write_items(
        workspace: &Workspace,
        caller: &Caller,
        (now, file_verbs): (u64, &[&str]),
        items: Option<&[Vec<String>]>,
    ) -> bool {
        let id = workspace.id().to_string();
        let mut whole = vec![collab_types::document_node(
            &id,
            FILES_APP,
            &tree::document_id(),
        )];
        whole.extend(file_verbs.iter().map(|verb| {
            TreePath::workspace(&id).joined(&fs_protocol::file_action::verb_node(None, verb))
        }));
        let cx = Context::at_secs(now);
        let actor = tilo_broker_core::BrokerActor::for_caller(caller);
        actor.with_authority_in(workspace, |authority| match items {
            Some(items) => items.iter().all(|chain| {
                let chain: Vec<TreePath> = (chain.iter())
                    .map(|item| fs_protocol::file_action::node_scope(&id, item))
                    .collect();
                let item = Item {
                    whole: &whole,
                    chain: &chain,
                };
                authority.decide_item(item, ActionKind::Undoable, &cx) == Answer::Allow
            }),
            None => !authority.ruled_nodes(&cx).any(|node| {
                fs_protocol::file_action::node_of_scope(node).is_some()
                    && authority.denied_on(std::slice::from_ref(node), ActionKind::Undoable, &cx)
            }),
        })
    }

    /// The nodes of `reads` of `workspace` that `caller` may not read now: of each chain (an item
    /// by its node, then each folder's above it, nearest first), the outermost a rule keeps
    /// them from reading and every node inside it. Decided by the one rule on an item
    /// ([`tilo_action_policy::item`]) as a read of the tree is: with the tree's records and
    /// listing it as the whole.
    pub(super) fn unread_items(
        workspace: &Workspace,
        caller: &Caller,
        now: u64,
        reads: &[Vec<String>],
    ) -> HashSet<String> {
        let id = workspace.id().to_string();
        let whole = [
            collab_types::document_node(&id, FILES_APP, &tree::document_id()),
            TreePath::workspace(&id).joined(&fs_protocol::file_action::verb_node(None, tree::LIST)),
        ];
        let cx = Context::at_secs(now);
        let actor = tilo_broker_core::BrokerActor::for_caller(caller);
        actor.with_authority_in(workspace, |authority| {
            // A node's answer holds for every chain through it: the folders above it are the same.
            let mut readable: HashMap<&str, bool> = HashMap::new();
            let mut unread = HashSet::new();
            for chain in reads {
                let scopes: Vec<TreePath> = (chain.iter())
                    .map(|item| fs_protocol::file_action::node_scope(&id, item))
                    .collect();
                for at in (0..chain.len()).rev() {
                    let (Some(node), Some(above)) = (chain.get(at), scopes.get(at..)) else {
                        break;
                    };
                    let allowed = *readable.entry(node).or_insert_with(|| {
                        let item = Item {
                            whole: &whole,
                            chain: above,
                        };
                        authority.decide_item(item, ActionKind::Read, &cx) == Answer::Allow
                    });
                    if !allowed {
                        unread.extend(chain.iter().take(at.saturating_add(1)).cloned());
                        break;
                    }
                }
            }
            unread
        })
    }

    fn file_verbs_of(verb: &str) -> &'static [&'static str] {
        match collab_types::files_call_verbs(verb) {
            // Taking a call back may undo any of what the tree takes.
            [] => &fs_protocol::file_action::verbs::ALL,
            carried_out => carried_out,
        }
    }

    /// What the caller said of the invocation it makes this call the work of, and the context
    /// the tree's change is made in. The group is the host's to say; the request itself is kept
    /// where the tree is changed ([`FilesPutCall`]).
    fn caller_context(caller: &Caller, request: &InvokeRequest) -> tilo_actions::ActionContext {
        let said = request.context.as_ref();
        let group = match caller.agent_session() {
            Some(mut group) => {
                group.session = request.said_session_name();
                if let Some(label) =
                    said_invocation_title(request).or_else(|| group.session.clone())
                {
                    group.label = Some(label);
                }
                group.declared_id = said_invocation_id(request);
                Some(group)
            }
            None => said
                .and_then(|context| context.group.clone())
                .filter(|group| group.kind != tilo_actions::context::AGENT_SESSION_GROUP),
        };
        // Every change the workspace keeps names who made it: the caller the dispatch admitted,
        // with the agent it named, as the one the invocation the change keeps is signed by. What
        // the call says of its own invoker is no proof of who made it.
        let invoker = tilo_actions::ActionInvoker::admitted(caller.acting())
            .named(caller.agent_name().map(str::to_owned));
        tilo_actions::ActionContext {
            group,
            purpose: said.and_then(|context| context.purpose.clone()),
            gesture: said.and_then(|context| context.gesture),
            source_invocation: Some(request.invocation),
            ..tilo_actions::ActionContext::default()
        }
        .with_invoker(invoker)
    }

    /// The workspace `caller` asks in, and this device holds.
    fn workspace(&self, caller: &Caller) -> Result<(String, Workspace, WorkspaceId), String> {
        let id = caller
            .workspace()
            .ok_or("a call on a workspace's folder is made in a workspace")?;
        let workspace = self
            .folders
            .workspace(id)
            .ok_or("this device does not keep that workspace")?;
        let parsed = WorkspaceId::parse(id).ok_or("that workspace has no id this device reads")?;
        Ok((id.to_owned(), workspace, parsed))
    }

    /// Whether `caller` may still make the change of `id`'s tree as `file_verbs`, now that it is
    /// ready, writing and reading `items` ([`tilo_broker_core::services::FilesConfirm`]): the
    /// same decision as before it was made ready, and each item it writes decided with the
    /// folders above it. Answered with what it reads that the caller may not read
    /// ([`Self::unread_items`]): the change reads those as missing, so a write of one is not
    /// decided here but answered by the change as for an item that is not there. `kept_out` is
    /// what the caller is told where a rule keeps them from writing one of the items.
    fn confirm(
        &self,
        caller: &Caller,
        (id, file_verbs): (&str, &'static [&str]),
        items: FilesItems<'_>,
        kept_out: &str,
    ) -> Result<Vec<String>, String> {
        let workspace = self
            .folders
            .workspace(id)
            .ok_or_else(|| crate::i18n::t("files-workspace-gone"))?;
        let now = self.folders.now();
        if !Self::may_change_tree(&workspace, caller, now, file_verbs) {
            return Err(crate::i18n::t("files-change-taken-back"));
        }
        let unread = Self::unread_items(&workspace, caller, now, items.reads);
        // What goes along with an item the change writes goes whole or not at all. An item the
        // caller cannot see is answered as missing by the change, and so is what is inside it.
        let taken: Vec<Vec<String>> = (items.taken.iter())
            .filter(|chain| !chain.iter().any(|node| unread.contains(node)))
            .cloned()
            .collect();
        let unread_taken = Self::unread_items(&workspace, caller, now, &taken);
        if !unread_taken.is_empty()
            || !Self::may_write_items(&workspace, caller, (now, file_verbs), Some(&taken))
        {
            tracing::warn!(
                caller = ?caller.acting(),
                "a change of a workspace's folder was refused: it would take along an item a \
                 rule keeps the caller from"
            );
            return Err(crate::i18n::t(TAKEN_KEPT_OUT));
        }
        let writes: Option<Vec<Vec<String>>> = items.writes.map(|writes| {
            (writes.iter())
                .filter(|chain| !chain.iter().any(|node| unread.contains(node)))
                .cloned()
                .collect()
        });
        if !Self::may_write_items(&workspace, caller, (now, file_verbs), writes.as_deref()) {
            tracing::warn!(
                caller = ?caller.acting(),
                "a change of a workspace's folder was refused: a rule keeps the caller from \
                 writing what it changes"
            );
            return Err(crate::i18n::t(writes.map_or(ANY_KEPT_OUT, |_| kept_out)));
        }
        Ok(unread.into_iter().collect())
    }

    fn open(&self, caller: &Caller, request: &InvokeRequest) -> Result<Outcome, String> {
        let (id, workspace, parsed) = self.workspace(caller)?;
        let arguments = Self::arguments(request);
        if !arguments.contains_key(wire::CONTENT) && !arguments.contains_key(wire::FILES) {
            return Err("a put names the file's `content`, or files as `files`".into());
        }
        if !Self::may_change_tree(
            &workspace,
            caller,
            self.folders.now(),
            &collab_types::FILES_OPEN_VERBS,
        ) {
            tracing::warn!(
                caller = ?caller.acting(),
                "putting a file into a workspace was refused: the workspace does not let the caller write its files"
            );
            return Err(crate::i18n::t("files-put-refused"));
        }
        Self::signed_for_agent(caller, request)?;
        let puts = self
            .folders
            .puts()
            .ok_or_else(|| crate::i18n::t("files-not-served"))?;
        let context = Self::caller_context(caller, request);
        let call = FilesPutCall { context, request };
        let confirm = |items: FilesItems<'_>| {
            let verbs: (&str, &'static [&str]) = (&id, &collab_types::FILES_OPEN_VERBS);
            self.confirm(caller, verbs, items, PUT_KEPT_OUT)
        };
        puts.put(parsed, &arguments, Some(call), &confirm)
            .map(|value| Ok(Self::output(value)))
    }

    fn change(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        verb: &str,
    ) -> Result<Outcome, String> {
        let (id, workspace, parsed) = self.workspace(caller)?;
        let file_verbs = Self::file_verbs_of(verb);
        if !Self::may_change_tree(&workspace, caller, self.folders.now(), file_verbs) {
            return Err(crate::i18n::t("files-change-refused"));
        }
        let puts = self
            .folders
            .puts()
            .ok_or_else(|| crate::i18n::t("files-not-served"))?;
        let arguments = Self::arguments(request);
        let context = Self::caller_context(caller, request);
        let call = FilesPutCall { context, request };
        let confirm =
            |items: FilesItems<'_>| self.confirm(caller, (&id, file_verbs), items, CHANGE_KEPT_OUT);
        puts.change(parsed, verb, &arguments, Some(call), &confirm)
            .map(|value| Ok(Self::output(value)))
    }

    /// Refuse a call an agent makes under no key of its own.
    fn signed_for_agent(caller: &Caller, request: &InvokeRequest) -> Result<(), String> {
        if caller.acting().is_agent()
            && request.signed.as_deref().is_none_or(|signed| {
                !tilo_server_protocol::invocation::signs_for(caller.acting(), signed)
            })
        {
            return Err(KEYLESS_AGENT.to_owned());
        }
        Ok(())
    }

    /// What the tree answered as the call's output.
    fn output(value: Value) -> ActionOutput {
        ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        }
    }
}

/// The agent-session group `request` says it is a step of, as the client wrote it.
fn said_group(request: &InvokeRequest) -> Option<&tilo_actions::WorkGroup> {
    request
        .context
        .as_ref()?
        .group
        .as_ref()
        .filter(|group| group.kind == tilo_actions::context::AGENT_SESSION_GROUP)
}

/// What the agent called the group `request` says it is a step of, as History names the
/// invocation's changes: words for people to read, never the group itself, which is the host's
/// to say.
fn said_invocation_title(request: &InvokeRequest) -> Option<String> {
    let title = tilo_actions::context::one_line(
        said_group(request)?.label.as_deref()?,
        tilo_actions::context::MAX_LABEL_CHARS,
    )?;
    (request.said_session_name().as_deref() != Some(title.as_str())).then_some(title)
}

/// The id the agent gave the group `request` says it is a step of, as History keeps it with each
/// change.
fn said_invocation_id(request: &InvokeRequest) -> Option<String> {
    let id = said_group(request)?.declared_id.as_deref()?;
    ((1..=MAX_INVOCATION_ID).contains(&id.len()) && id.chars().all(|c| c.is_ascii_graphic()))
        .then(|| id.to_owned())
}

impl Admits for LocalFiles {
    const PROVIDER: &'static str = tilo_actions::remote::DEVICE_FILES_PROVIDER;
    const APP: &'static str = wire::APP;

    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        let mut actions = vec![wire::OPEN];
        actions.extend_from_slice(&tree::TREE_VERBS);
        top_level(actions.into_iter().map(Self::descriptor).collect())
    }

    fn start(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        // The folder answers where the tree's sync runs: a change waits for the workspace's
        // records, driven by the device's own runtime, so it is made on a thread of its own
        // rather than parked on a runtime the caller may be inside. A thread that is no
        // runtime's makes it here.
        if tokio::runtime::Handle::try_current().is_ok() {
            // The folder's writer is made here, where a runtime is current, so the watch of the
            // trees deleted meanwhile runs on that runtime; the call itself is made off it.
            drop(self.folders.puts());
            let (answered, heard) = std::sync::mpsc::sync_channel(1);
            let (this, caller, request, admitted) = (
                self.clone(),
                caller.clone(),
                request.clone(),
                admitted.clone(),
            );
            std::thread::Builder::new()
                .name("tilo-files-call".to_owned())
                .spawn(move || {
                    let _ = answered.send(this.start_here(&caller, &request, &admitted));
                })
                .map_err(|error| error.to_string())?;
            return heard
                .recv()
                .map_err(|_| "the folder's call ended without an answer".to_owned())?;
        }
        self.start_here(caller, request, admitted)
    }
}

impl LocalFiles {
    /// [`Admits::start`] as it is made, on a thread that drives the device's runtime.
    fn start_here(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        _admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        let address = &request.target.address;
        if address.resource != wire::FOLDER {
            return Err("the device's folder answers no such resource".into());
        }
        let action = address.action.as_str();
        if action == wire::OPEN {
            return self.open(caller, request).map(Pending::ready);
        }
        if tree::is_tree_verb(action) {
            return self.change(caller, request, action).map(Pending::ready);
        }
        Err(format!(
            "`{action}` is no verb of the workspace's own folder"
        ))
    }
}

#[cfg(test)]
#[path = "local_files_tests.rs"]
mod tests;
