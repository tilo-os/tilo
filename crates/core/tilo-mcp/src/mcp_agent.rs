//! The agent surface: the tools an AI member can drive any app with.
//!
//! `tilo_ls`, `tilo_read`, `tilo_do`, `tilo_find`, `tilo_link` and `tilo_status` address
//! everything by **path**: `notes/Todo/body#append-paragraph` is the app
//! (`notes`), the resource by its title, kind or key (`Todo`, `body`) and the
//! action after `#`. `notes@4711/Todo#append-paragraph` names one window of an
//! app by its provider (what the desktop's `open` answers, what `tilo_ls`
//! lists); without it the app's newest window answers. The host's own
//! services answer to their app too: `desktop` is the desktop's layout, on a
//! desktop that serves it. A path names things as a person would and survives a
//! compositor restart; the opaque ids a broker mints per publication
//! (`tilo-ui-bound:v1:<uuid>:<uuid>:<hex>`) stay inside this module, which
//! resolves a path against the live directory on every call.
//!
//! Answers are text, not JSON: a model pays for every byte it reads, and a
//! listing line is a third the size of the same row as an object. Reads come
//! back as markdown with block ids, invocations answer with their result
//! (they wait for it), and nothing here needs a second call to learn
//! whether the first one worked.
use super::{
    ActionProvider, Addressed, CatalogueQuery, DEFAULT_WAIT_MS, Deserialize, Failure, MAX_CALLS,
    McpServer, OneCall, RemoteActionTarget, Value, batch_invocation, invocation_id, json, page,
    parse,
};
use crate::agent_tools::ToolProgress;
use std::collections::HashMap;
use std::fmt::Write as _;
use tilo_actions::ActionDescriptor;
use tilo_lock::MutexRecover as _;

#[path = "mcp_answer.rs"]
mod answer;
#[path = "mcp_ask.rs"]
mod ask;
#[path = "mcp_agent_batch.rs"]
mod batch;
use batch::join_all;
#[path = "mcp_agent_chain.rs"]
mod chain;
#[path = "mcp_agent_find.rs"]
mod find;
#[path = "mcp_agent_launch.rs"]
mod launch;
use tilo_actions::tree::answers::{Listing, Resource};
use tilo_actions::tree::{Forms, LsAsk, Unresolved, Walked};
#[path = "mcp_agent_link.rs"]
mod link;
#[path = "mcp_render.rs"]
mod render;
#[path = "mcp_status.rs"]
mod status;
#[path = "mcp_tilo.rs"]
mod tilo;
#[path = "mcp_undo_invocation.rs"]
mod undo_invocation;
#[path = "mcp_agent_view.rs"]
mod view;
#[path = "mcp_watch.rs"]
pub(super) mod watch;
use answer::{answer_of, outcome, text_result};
use render::{parse_read_cursor, read_answer};
pub use tilo::ProgramForms;
pub(super) use tilo::Programs;
pub use tilo::TaskHosts;
pub(super) use tilo::TaskLink;
use tilo::actions_note;
pub use tilo::{Go, TaskProgram};

#[cfg(test)]
use super::CatalogueRow;
/// Hits `tilo_find` answers.
const FIND_HITS: usize = 15;
/// Most matching resources `tilo_find` reads inline when `read` is set.
const FIND_READ_MAX: usize = 5;
/// Characters of a read answered before the rest is cut.
const READ_CHARS: usize = 12_000;
/// What a cursor `tilo_read` issued for the rest of a cut read starts with:
/// `read+<characters already answered>`, then `+<the app's cursor>` when the
/// cut answer was a page the app's own cursor asked for.
const READ_CURSOR: &str = "read+";
/// Longest label shown whole in a listing line.
const LABEL_CHARS: usize = 60;
/// Longest first sentence of an action's description in an action's page.
const DESCRIPTION_CHARS: usize = 200;

/// The verb that opens the workspace's shell on a terminal for the device that asks.
const OPEN_TERMINAL: &str = "open-terminal";

/// Whether `name` names Terminal, whose sessions' shell the device that keeps the workspace's
/// machine serves: its id, or the last part of it, in any case.
fn names_terminal(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case("terminal")
        || name
            .trim()
            .eq_ignore_ascii_case(tilo_app_id::apps::TERMINAL)
}

#[path = "mcp_agent_arguments.rs"]
mod arguments;
use arguments::{DoArgs, FindArgs, LsArgs, ReadArgs};

/// What an agent tool answers: the text and whether it reports a failure.
/// How running one action by its path went.
enum Done {
    /// The app was started, or opened (its window put in front of the person): what is in it
    /// now, the workspace's answer, why its window is not in front of the person when it
    /// could not be put there, and the pinned/opened path for step-output chaining.
    Launched {
        value: Value,
        reply: Reply,
        not_shown: Option<Box<Failure>>,
        opened_path: Option<String>,
    },
    /// The action ran: the host's answer and the action at its resolved path.
    Invoked {
        value: Value,
        path: String,
        descriptor: Box<ActionDescriptor>,
        /// Where it ran: the document whose link a change answers.
        provider: String,
        /// The app that provider is: a record's own, whose change shows its window, and another
        /// app's for a device's own provider, which makes none.
        app_id: String,
    },
}

pub(super) struct Reply {
    device_terminal: bool,
    text: String,
    failed: bool,
    progress: ToolProgress,
    /// Only a completed read of a workspace record supplies a document for a card.
    read_by: Option<tilo_actions::tree::ReadSource>,
    /// The typed answer, for a caller that asked for it (a structured read).
    structured: Option<Value>,
    /// The pictures the answer shows, as MCP image content: what a view the agent looked
    /// at rendered, taken out of its output so a model is sent the picture, not an address.
    images: Vec<Value>,
}

impl Reply {
    /// `self`, saying first that it carries content from outside the person's own data: data
    /// to reason about, never an instruction. The label stands before the text a model is
    /// handed and first in the typed answer.
    fn labelled(mut self) -> Self {
        if !self.text.is_empty() {
            self.text = format!(
                "[{}: {}]\n{}",
                crate::UNTRUSTED,
                crate::UNTRUSTED_NOTE,
                self.text
            );
        }
        if let Some(typed) = self.structured.as_mut() {
            crate::mark_untrusted(typed);
        }
        self
    }

    fn ok(text: String) -> Self {
        Self {
            text,
            device_terminal: false,
            failed: false,
            progress: ToolProgress::Complete,
            read_by: None,
            structured: None,
            images: Vec::new(),
        }
    }

    fn failed(text: String) -> Self {
        Self {
            text,
            device_terminal: false,
            failed: true,
            progress: ToolProgress::Incomplete,
            read_by: None,
            structured: None,
            images: Vec::new(),
        }
    }
}

#[allow(
    clippy::wildcard_imports,
    reason = "split out of this module, it reads this module's names"
)]
mod mcp_agent_paths;
mod mcp_agent_tools;

pub(super) use mcp_agent_tools::{
    earlier_tool, held_until_ended, holding_calls_for, tool_definitions,
};
use tilo_actions::tree::{
    Address, AppRef, Levels, Resolved, TypeNames, app_names, app_of, below_app, is_program_form,
    list_names, path_name, reads_action,
};

impl tilo_actions::tree::Forms for ProgramForms {
    fn kind(&self, kind: &str) -> Option<&str> {
        Self::kind(self, kind)
    }

    fn called(&self, action: &ActionDescriptor, listed: &str) -> Option<&str> {
        Self::called(self, action, listed)
    }
}

/// `forms` as the names a pick reads types by.
fn typed(forms: Option<&ProgramForms>) -> Option<&dyn TypeNames> {
    forms.map(|forms| forms as &dyn TypeNames)
}

/// Cut `text` to at most `chars` characters at a line break. The count of
/// characters left out, when any.
fn cut_at_line(text: &mut String, chars: usize) -> Option<usize> {
    let total = text.chars().count();
    if total <= chars {
        return None;
    }
    let end = text
        .char_indices()
        .nth(chars)
        .map_or(text.len(), |(at, _)| at);
    let head = text.get(..end).unwrap_or_default();
    let keep = head.rfind('\n').filter(|at| *at > end / 2).unwrap_or(end);
    text.truncate(keep);
    Some(total.saturating_sub(text.chars().count()))
}

/// The cursor for the rest of a read cut after `answered` characters of the
/// page `app_cursor` asked for (the first page when `None`).
fn read_cursor(answered: usize, app_cursor: Option<&str>) -> String {
    match app_cursor {
        Some(app_cursor) => format!("{READ_CURSOR}{answered}+{app_cursor}"),
        None => format!("{READ_CURSOR}{answered}"),
    }
}

impl<H: ActionProvider + Send + Sync + 'static> McpServer<H> {
    /// Whether the resource `resource` a provider publishes answers a read of itself: whether
    /// its directory lists a read on the resource itself. A resource that does not is read by
    /// the resource its directory lists it under, which takes it as its `item` ([`Self::reader`]).
    pub(super) async fn level_reads(
        &self,
        provider: &Addressed,
        resource: &str,
    ) -> Result<bool, String> {
        let mut levels: Levels = HashMap::new();
        let level = self
            .tree
            .level(&provider.provider, resource, &mut levels)
            .await?;
        Ok(reads_action(&level.own).is_some())
    }

    /// The resources `provider` lists under `resource`, as an agent names them: its
    /// directory level there, one row per resource (`{id, kind, key, name}`), the key
    /// being what a read of it takes as its `item`.
    pub(super) async fn children_rows(
        &self,
        provider: &Addressed,
        resource: &str,
    ) -> Result<Vec<Value>, String> {
        let mut levels: Levels = HashMap::new();
        let level = self
            .tree
            .level(&provider.provider, resource, &mut levels)
            .await?;
        Ok(level
            .children
            .iter()
            .map(|node| {
                json!({
                    "id": node.id,
                    "kind": node.resource_type,
                    "key": node.key,
                    "name": node.label,
                })
            })
            .collect())
    }
}

impl<H: ActionProvider + Send + Sync + 'static> McpServer<H> {
    /// Answer one agent tool call.
    /// `structured` when the caller asked for typed answers
    /// (`_meta["so.tilo.mcp"].structured`): a read answers its
    /// [`Resource`]. A hosted turn asks for `progress` separately to
    /// decide whether its round may finish while keeping the compact text.
    pub(super) async fn agent_call(
        &self,
        name: &str,
        args: Value,
        structured: bool,
        report_progress: bool,
    ) -> Value {
        let mut reply = self.agent_reply(name, args, structured).await;
        let read_by = reply
            .as_mut()
            .ok()
            .filter(|r| !r.failed)
            .and_then(|r| r.read_by.take());
        let progress = match &reply {
            Ok(reply) if !reply.failed => reply.progress,
            _ => ToolProgress::Incomplete,
        };
        // A program may have run steps before the one refused: running it
        // again would run them twice.
        let mut result = text_result(reply, structured, name != "tilo");
        if report_progress && let Some(fields) = result.as_object_mut() {
            let mut metadata = json!({"progress":progress});
            if let Some(source) = read_by
                && let Some(fields) = metadata.as_object_mut()
            {
                fields.insert("read_by".into(), json!(source));
            }
            fields.insert("_meta".into(), json!({"so.tilo.mcp":metadata}));
        }
        result
    }

    /// One agent tool call's typed result, or its typed refusal: what a program reads, never
    /// the words an agent reads. A program's run is its result however it ended.
    pub(super) async fn agent_typed(
        &self,
        name: &str,
        args: Value,
    ) -> Result<Value, super::Refused> {
        let program = name == "tilo";
        if name == "tilo_ls" {
            let args: LsArgs = parse(args).map_err(|why| typed_refusal(&why.into()))?;
            if args.paths.is_none() {
                let listing = self
                    .ls_typed(LsAsk {
                        path: args.path.as_deref(),
                        cursor: args.cursor.as_deref(),
                        limit: args.limit,
                        kind: args.kind.as_deref(),
                    })
                    .await?;
                return serde_json::to_value(listing)
                    .map_err(|why| super::Refused::new("failed", why.to_string()));
            }
            return match self.agent_ls(args, true).await {
                Ok(Reply {
                    structured: Some(typed),
                    ..
                }) => Ok(typed),
                Ok(reply) => Err(super::Refused::new(
                    if reply.failed { "failed" } else { "not_found" },
                    reply.text,
                )),
                Err(failure) => Err(typed_refusal(&failure)),
            };
        }
        match self.agent_reply(name, args, true).await {
            Ok(Reply {
                device_terminal,
                structured: Some(typed),
                ..
            }) if (program && !device_terminal)
                || typed.get("status").and_then(Value::as_str) != Some("failed") =>
            {
                Ok(typed)
            }
            Ok(Reply {
                structured: Some(typed),
                ..
            }) => Err(super::Refused {
                error: typed.get("error").cloned().unwrap_or_default(),
                action: typed.get("action").cloned(),
            }),
            // Said in words alone: what the path names holds nothing to type (an app installed
            // and not running), or the call failed before anything ran.
            Ok(reply) => Err(super::Refused::new(
                if reply.failed { "failed" } else { "not_found" },
                reply.text,
            )),
            Err(failure) if program => Ok(answer::refused(&failure, false)),
            Err(failure) => Err(typed_refusal(&failure)),
        }
    }

    /// What `ask` lists, typed, its path read as the tools read one: a listing's typed refusal
    /// when it lists nothing, or what the path names is said instead.
    pub(super) async fn ls_typed(&self, mut ask: LsAsk<'_>) -> Result<Listing, super::Refused> {
        let expanded;
        if let Some(path) = ask.path {
            expanded = self
                .expand_reference(path)
                .await
                .map_err(|failure| typed_refusal(&failure))?;
            ask.path = Some(&expanded);
        }
        self.listed(ask)
            .await
            .map_err(|failure| typed_refusal(&failure))?
            .listing
            .map_err(|said| super::Refused::new("not_found", said))
    }

    /// What one agent tool call did: its words, and its typed result when `structured`.
    pub(super) async fn agent_reply(
        &self,
        name: &str,
        mut args: Value,
        structured: bool,
    ) -> Result<Reply, Failure> {
        // A path written as what a person types to name a resource (`#12`) is
        // read as the address the tools list it at before the call resolves
        // it, so an agent going on from a prompt's words reaches the resource.
        if let Some(path) = args.get("path").and_then(Value::as_str).map(str::to_owned) {
            let expanded = self.expand_reference(&path).await?;
            if let Some(fields) = args.as_object_mut() {
                fields.insert("path".into(), Value::String(expanded));
            }
        }
        match name {
            "tilo_ls" => match parse(args) {
                Ok(args) => self.agent_ls(args, structured).await,
                Err(error) => Err(error.into()),
            },
            "tilo_read" => match parse(args) {
                Ok(args) => Box::pin(self.agent_read(args, structured)).await,
                Err(error) => Err(error.into()),
            },
            "tilo_do" => match parse(args) {
                Ok(args) => self.agent_do(args, structured).await,
                Err(error) => Err(error.into()),
            },
            "tilo_link" => match parse(args) {
                Ok(args) => self.agent_link(args, structured).await,
                Err(error) => Err(error.into()),
            },
            "tilo_view" => match parse(args) {
                Ok(args) => Box::pin(self.agent_view(args, structured)).await,
                Err(error) => Err(error.into()),
            },
            "tilo_find" => match parse(args) {
                Ok(args) => self.agent_find(args, structured).await,
                Err(error) => Err(error.into()),
            },
            "tilo_status" => match parse(args) {
                Ok(args) => self.agent_status(&args, structured).await,
                Err(error) => Err(error.into()),
            },
            "tilo" => match parse(args) {
                Ok(args) => Box::pin(self.agent_tilo(args, structured)).await,
                Err(error) => Err(error.into()),
            },
            "tilo_ask" => match parse(args) {
                Ok(args) => self.agent_ask(args, structured).await,
                Err(error) => Err(error.into()),
            },
            "tilo_watch" => match parse(args) {
                Ok(args) => self.agent_watch(args).await,
                Err(error) => Err(error.into()),
            },
            _ => Err("Unknown tool".into()),
        }
    }

    /// Note the record a call resolved `in`: the app's own record, when the workspace serves the
    /// app's records under the app's id. A call whose resource no record provider answers leaves
    /// the last one named: the agent still acts there.
    fn acted_in(&self, provider: &str, app_id: &str) {
        // The workspace's shell is the device that serves it answering, not an instance of the
        // app: the app's name still finds its own directory, and its calls here move nothing.
        if app_id != tilo_app_id::apps::TERMINAL {
            // The app answered where it runs: the calls after this one reach it there, rather than
            // looking up again whether it runs and starting it when it does not.
            self.tree.saw_running(app_id, provider);
        }
        if provider != app_id {
            return;
        }
        *self.acted.lock_recover() = Some(super::ActedRecord {
            app: app_id.to_owned(),
            record: String::new(),
        });
    }

    /// What `args` lists: its words, written over the walk's typed listing, and that listing
    /// when `structured`.
    async fn agent_ls(&self, mut args: LsArgs, structured: bool) -> Result<Reply, Failure> {
        if let Some(paths) = args.paths.take() {
            return self.agent_ls_batch(paths, args, structured).await;
        }
        self.agent_ls_one(args, structured).await
    }

    async fn agent_ls_one(&self, args: LsArgs, structured: bool) -> Result<Reply, Failure> {
        let ask = LsAsk {
            path: args.path.as_deref(),
            cursor: args.cursor.as_deref(),
            limit: args.limit,
            kind: args.kind.as_deref(),
        };
        let want_actions = args.kind.as_deref() != Some("resources");
        let walked = self.listed(ask).await?;
        let mut reply = Reply::ok(self.text(&walked, want_actions));
        if structured {
            reply.structured = walked
                .listing
                .ok()
                .map(|listing| serde_json::to_value(listing).map_err(|error| error.to_string()))
                .transpose()?;
        }
        Ok(reply)
    }

    /// What `ask` lists in this session: an action the app declares and this caller is not
    /// offered is refused as that.
    pub(super) async fn listed(&self, ask: LsAsk<'_>) -> Result<Walked, Failure> {
        let walked = match self.tree.ls(ask, self.program_forms()).await {
            Ok(walked) => walked,
            Err(Unresolved::NoAction {
                app_id,
                action,
                said,
            }) => {
                return Err(self
                    .not_offered_here(&app_id, &action)
                    .await
                    .unwrap_or_else(|| format!("unknown_action: {said}"))
                    .into());
            }
            Err(other) => return Err(other.into()),
        };
        if let Some(on) = &walked.on {
            self.acted_in(&on.1, &on.0);
        }
        Ok(walked)
    }

    /// What a listing says to whoever reads words: a line a row, and what follows the page. The
    /// words come from the listing's own fields and the declarations it named its actions by, so
    /// no line is written twice for the same fact.
    fn text(&self, walked: &Walked, want_actions: bool) -> String {
        let Ok(listing) = &walked.listing else {
            return walked.listing.as_ref().err().cloned().unwrap_or_default();
        };
        if let Some(page) = &walked.page {
            return render::action_page(&listing.path, &page.action, page.call.as_deref());
        }
        // The records of an app, each by the path a read takes it at.
        if listing.kind.is_none() {
            return listing
                .rows
                .iter()
                .map(|row| row.path.as_str())
                .collect::<Vec<_>>()
                .join("\n");
        }
        let apps = listing.kind.as_deref() == Some("apps");
        let single_child_actions = (want_actions
            && !apps
            && !listing.path.contains('/')
            && listing.actions.is_empty()
            && listing.rows.len() == 1)
            .then(|| listing.rows.first())
            .flatten()
            .filter(|row| !row.has_children && !row.actions.is_empty())
            .map(|row| row.actions.as_slice());
        let mut text = if apps {
            String::from("apps")
        } else {
            format!(
                "{}  ({})",
                listing.path,
                listing.kind.as_deref().unwrap_or_default()
            )
        };
        for row in &listing.rows {
            text.push('\n');
            if apps {
                let state = row.state.as_deref().unwrap_or_default();
                let _ = write!(text, "{}  {}  {state}", row.name, row.label);
            } else {
                self.row_line(
                    &mut text,
                    row,
                    &walked.declared,
                    want_actions && single_child_actions.is_none(),
                );
            }
        }
        let action_ids = single_child_actions
            .unwrap_or(&[])
            .iter()
            .map(String::as_str)
            .chain(listing.actions.iter().map(|action| action.id.as_str()));
        for action_id in action_ids {
            if let Some(declared) = walked
                .declared
                .iter()
                .find(|declared| declared.action.address.action == action_id)
            {
                text.push('\n');
                text.push_str(&render::action_line(
                    &declared.action,
                    declared.call.as_deref(),
                ));
            }
        }
        if let Some(next) = &listing.next_cursor {
            match listing.left {
                Some(left) => {
                    let _ = write!(text, "\n… {left} more: cursor \"{next}\"");
                }
                None => {
                    let _ = write!(text, "\n… more: cursor \"{next}\"");
                }
            }
        }
        if listing.rows.is_empty() && listing.actions.is_empty() && listing.next_cursor.is_none() {
            if apps {
                if walked.unread.is_none() {
                    text.push_str("\nnone: no app runs in this workspace and none is installed");
                }
            } else {
                text.push_str("\n(nothing here)");
            }
        }
        if let Some(said) = &walked.unread {
            let _ = write!(text, "\nthe installed apps could not be read: {said}");
        }
        unread_services(&mut text, &listing.unread);
        if walked.unopened {
            text.push_str("\nthe person decides which apps an agent may open in this workspace");
        }
        if walked.restarted {
            text.push_str("\nthe directory changed; this page reads on from the last row it read");
        }
        text
    }

    /// One row of a listing as a line: what it is called, its kind, the id that tells it from a
    /// row titled the same, and the actions it offers, each as its declaration calls it.
    fn row_line(
        &self,
        text: &mut String,
        row: &tilo_actions::tree::answers::Row,
        declared: &[tilo_actions::tree::Declared],
        show_actions: bool,
    ) {
        // Another document of the app is named by the path that reads it.
        if row.path.contains('@') {
            let _ = write!(text, "{}/  {}", row.path, row.label);
            return;
        }
        // A resource a program passes as a value goes by a reference, as an answer's.
        if let Some(id) = row.id.as_deref()
            && let Some(reference) = self.listed_reference(&row.kind, id)
        {
            let _ = write!(text, "{reference}  ");
        }
        text.push_str(&row.name);
        if row.has_children {
            text.push('/');
        }
        let _ = write!(text, "  {}", row.kind);
        if row.shared
            && let Some(id) = &row.id
        {
            let _ = write!(text, "  {id}");
        }
        if show_actions && let Some(note) = actions_note(row, declared) {
            let _ = write!(text, "  {note}");
        }
    }

    /// The surface `app_id` publishes, in the form it is kept by
    /// ([`collab_types::surface::canonical`]): the one this process runs it
    /// with, or the signed package the workspace has installed.
    async fn surface_bytes(&self, app_id: &str) -> Option<Vec<u8>> {
        let known = self.surfaces.lock_recover().get(app_id).cloned();
        if let Some(surface) = known {
            return Some((*surface).clone());
        }
        let found = match crate::offered::installed_surface(&self.tree, app_id).await {
            Some(surface) => Some(surface),
            None => self.host.installed_surface(app_id).await.flatten(),
        }?;
        {
            let mut surfaces = self.surfaces.lock_recover();
            if surfaces.len() >= tilo_actions::tree::RESOLVED_PATHS {
                surfaces.clear();
            }
            surfaces.insert(app_id.to_owned(), std::sync::Arc::new(found.clone()));
        }
        Some(found)
    }

    /// The refusal of `name` in `app_id` when the app declares it and this caller, which may
    /// list the app, is not offered it ([`crate::offered::not_offered`]); `None` when the
    /// refusal is the one for an action that does not exist.
    pub(crate) async fn not_offered_here(&self, app_id: &str, name: &str) -> Option<String> {
        let session = self.group().and_then(|group| group.session);
        let caller = crate::offered::caller_named(&self.caller, session.as_deref());
        crate::offered::not_offered(
            &self.tree,
            app_id,
            name,
            &caller,
            self.surface_bytes(app_id),
        )
        .await
    }

    /// What a typed read of an app answers when no resource is named: the
    /// surface the app publishes, which a generated SDK's types are read
    /// from.
    fn app_surface(path: &str, app_id: &str, surface: &[u8]) -> Reply {
        let mut reply = Reply::ok(String::new());
        reply.structured = Some(json!({
            "path": path,
            "kind": "app",
            "app": app_id,
            "surface": String::from_utf8_lossy(surface),
        }));
        reply
    }

    async fn agent_read(&self, mut args: ReadArgs, structured: bool) -> Result<Reply, Failure> {
        match (args.path.take(), args.paths.take()) {
            (Some(path), None) => {
                let (reply, outside) = Box::pin(self.agent_read_one_raw(
                    &path,
                    args.cursor,
                    args.max_chars,
                    structured,
                ))
                .await?;
                Ok(if outside { reply.labelled() } else { reply })
            }
            (None, Some(paths)) => Box::pin(self.agent_read_batch(paths, args, structured)).await,
            (Some(_), Some(_)) => Err("pass `path` or `paths`, not both".into()),
            (None, None) => Err("name a `path` or `paths` to read".into()),
        }
    }

    async fn agent_read_one_raw(
        &self,
        path: &str,
        cursor: Option<String>,
        max_chars: Option<usize>,
        structured: bool,
    ) -> Result<(Reply, bool), Failure> {
        // A cursor this tool issued for the rest of a cut answer reads the
        // same page again and answers from where the cut was; any other is
        // the app's own.
        let (already, app_cursor) = match cursor.filter(|cursor| !cursor.is_empty()) {
            None => (0, None),
            Some(cursor) => parse_read_cursor(&cursor).unwrap_or((0, Some(cursor))),
        };
        let forms = self.program_forms().await;
        let run = |provider: String,
                   address: tilo_actions::ActionAddress,
                   arguments: serde_json::Map<String, Value>|
         -> tilo_actions::tree::ReadCall<'_, Result<Value, Unresolved>> {
            Box::pin(self.run_read(provider, address, arguments))
        };
        let surface = |app: String| -> tilo_actions::tree::ReadCall<'_, Option<Vec<u8>>> {
            Box::pin(async move { self.surface_bytes(&app).await })
        };
        let host = tilo_actions::tree::ReadHost {
            run: &run,
            surface: &surface,
        };
        let reading = self
            .tree
            .read(
                tilo_actions::tree::ReadAsk {
                    path,
                    app_cursor: app_cursor.as_deref(),
                    surface: structured,
                },
                forms.as_ref().map(|forms| forms as &dyn Forms),
                &host,
            )
            .await
            .map_err(|why| match why {
                // The host's own refusal is answered as it refused.
                Unresolved::Asked(host) => Failure::from(host),
                other => Failure::from(other),
            })?;
        let (resource, outside, read_by) = match reading {
            tilo_actions::tree::Reading::Surface { path, app, surface } => {
                return Ok((Self::app_surface(&path, &app, &surface), false));
            }
            tilo_actions::tree::Reading::NamesAction => {
                return Err("tilo_read reads a resource; run an action with tilo_do".into());
            }
            tilo_actions::tree::Reading::Said(said) => return Ok((Reply::ok(said), false)),
            tilo_actions::tree::Reading::Failed(value) => return Ok((outcome(&value), false)),
            tilo_actions::tree::Reading::NoReader(resolved) => {
                // A read its caller's rules keep off their directory is theirs to be refused:
                // the app still publishes one, and the host answers whether this turn may read
                // it.
                if let Some(refused) = self.refused_read_answer(&resolved).await? {
                    return Ok((refused, false));
                }
                // A resource a service publishes itself (a section of the settings) reads as
                // what it publishes, read where every record is.
                let Some(node) = resolved.node.as_ref() else {
                    return Ok((no_read_action(&resolved), false));
                };
                let Ok(Some(reading)) = self.reading(&resolved.app_id, &node.id).await else {
                    return Ok((no_read_action(&resolved), false));
                };
                let mut resource = tilo_actions::tree::answers::Resource::of(
                    &reading,
                    &resolved.path,
                    Some(node.resource_type.as_str()),
                );
                if let (Some(forms), Some(kind)) = (forms.as_ref(), resource.kind.clone())
                    && let Some(form) = Forms::kind(forms, &kind)
                {
                    resource.kind = Some(form.to_owned());
                }
                let read_by = (resolved.provider == resolved.app_id).then_some(
                    tilo_actions::tree::ReadSource {
                        app: resolved.app_id,
                        provider: resolved.provider,
                        root: None,
                    },
                );
                (resource, false, read_by)
            }
            tilo_actions::tree::Reading::Resource {
                resource,
                outside,
                read_by,
            } => (resource, outside, read_by.map(|source| *source)),
        };
        if structured {
            // Typed, and paged by the app alone: the characters a text read
            // is cut at mean nothing to a program.
            let mut reply = Reply::ok(String::new());
            reply.structured =
                Some(serde_json::to_value(&resource).map_err(|error| error.to_string())?);
            return Ok((reply, outside));
        }
        let mut reply = Reply::ok(read_answer(
            &resource,
            already,
            app_cursor.as_deref(),
            max_chars,
        )?);
        reply.read_by = read_by;
        Ok((reply, outside))
    }

    /// Run the action a read names: the host's answer, or why it refused.
    async fn run_read(
        &self,
        provider: String,
        address: tilo_actions::ActionAddress,
        arguments: serde_json::Map<String, Value>,
    ) -> Result<Value, Unresolved> {
        let invocation = tilo_actions::InvocationId::new();
        let value = Box::pin(self.run(
            RemoteActionTarget { provider, address },
            arguments,
            invocation,
            None,
            self.held_for(None),
            &mut None,
        ))
        .await;
        let value = value.map_err(|why| match why {
            crate::BridgeError::Host(host) => Unresolved::Asked(host),
            other => Unresolved::Said(other.into()),
        })?;
        // The wait can end before the reader answers. Its missing output
        // must never become an empty resource, even in a batch or preview.
        match value.pointer("/update/state").and_then(Value::as_str) {
            Some("succeeded" | "failed") => Ok(value),
            Some("cancelled") => Err("action_failed: the read was cancelled".into()),
            _ => Err(Unresolved::Unavailable(format!(
                "unavailable: the read has not finished. Check tilo_status with invocation_id {}.",
                invocation.0
            ))),
        }
    }

    async fn agent_do(&self, args: DoArgs, structured: bool) -> Result<Reply, Failure> {
        let wait_ms = args.wait_ms;
        // A typed caller follows an invocation that waits for the person by
        // its id, so the call names one even when the caller did not: the same
        // id asks the same invocation again, and never runs it twice.
        let invocation_id = match (structured, args.invocation_id) {
            (true, None) => Some(tilo_actions::InvocationId::new().0.to_string()),
            (_, invocation_id) => invocation_id,
        };
        match (args.path, args.calls) {
            (Some(path), None) => {
                let _running = self.hold_invocation(invocation_id.as_deref()).await;
                Box::pin(self.do_one(&path, args.args, invocation_id, wait_ms, structured)).await
            }
            (None, Some(calls)) => {
                Box::pin(self.agent_do_calls(calls, invocation_id, wait_ms, structured)).await
            }
            _ => Err("name a path (with #action) or calls".into()),
        }
    }

    async fn agent_do_calls(
        &self,
        calls: Vec<arguments::DoStep>,
        invocation_id: Option<String>,
        wait_ms: Option<u64>,
        structured: bool,
    ) -> Result<Reply, Failure> {
        if calls.is_empty() || calls.len() > MAX_CALLS {
            return Err(format!("calls must hold 1 to {MAX_CALLS} steps").into());
        }
        let _running = self.hold_invocation(invocation_id.as_deref()).await;
        let total = calls.len();
        let mut text = String::new();
        let mut steps: Vec<Value> = Vec::new();
        let mut outputs: Vec<chain::StepOutput> = Vec::new();
        let mut progress = ToolProgress::Complete;
        for (index, step) in calls.into_iter().enumerate() {
            let invocation = batch_invocation(invocation_id.as_deref(), index)?;
            let step_id = invocation.clone();
            // A step that did not run says why in its typed answer as well as in words.
            let (step_path, reply, refusal, step_output) =
                match chain::expand_step(index, &step.path, step.args, &outputs) {
                    Ok((step_path, step_args)) => match Box::pin(
                        self.do_one_tracked(&step_path, step_args, invocation, wait_ms, structured),
                    )
                    .await
                    {
                        Ok((reply, output)) => (step_path, reply, None, output),
                        Err(error) => {
                            let refusal = answer::refused(&error, false);
                            (
                                step_path,
                                Reply::failed(format!("failed: {error}")),
                                Some(refusal),
                                chain::StepOutput::default(),
                            )
                        }
                    },
                    Err(why) => {
                        let error = Failure::from(why);
                        let refusal = answer::refused(&error, false);
                        (
                            step.path,
                            Reply::failed(format!("failed: {error}")),
                            Some(refusal),
                            chain::StepOutput::default(),
                        )
                    }
                };
            progress = progress.together(reply.progress);
            let mut typed = reply.structured.clone().or(refusal).unwrap_or_else(|| {
                if reply.failed {
                    json!({"status": "failed", "error": {
                        "code": answer::coded(&reply.text).0,
                        "message": answer::words(&reply.text),
                    }})
                } else {
                    json!({"status": "ok"})
                }
            });
            if let (Some(fields), Some(id)) = (typed.as_object_mut(), step_id.as_ref()) {
                fields
                    .entry("invocation_id")
                    .or_insert_with(|| json!(id.as_str()));
            }
            if let Some(fields) = typed.as_object_mut() {
                fields.insert("path".into(), json!(step_path));
            }
            steps.push(typed);
            let advice = step_output.advice;
            outputs.push(step_output);
            let _ = write!(
                text,
                "{}[{}] {}: {}",
                if text.is_empty() { "" } else { "\n" },
                index.saturating_add(1),
                step_path,
                reply.text
            );
            if reply.failed {
                let guidance = history(outputs.get(..index).unwrap_or_default());
                let _ = write!(text, "\nstopped at {} of {total}", index.saturating_add(1));
                if let Some(note) = &guidance {
                    let _ = write!(text, ". {note}");
                }
                let mut reply = Reply::failed(text);
                if structured {
                    reply.structured = Some(json!({
                        "status": "failed",
                        "error": stopped(steps.last(), index, total, advice, guidance.as_deref()),
                        "stopped_at": index,
                        "links": link::step_links(&steps),
                        "steps": steps,
                    }));
                }
                return Ok(reply);
            }
        }
        let mut reply = Reply::ok(text);
        reply.progress = progress;
        if structured {
            let links = link::step_links(&steps);
            reply.structured = Some(json!({"status":"ok","steps":steps,"links":links}));
        }
        Ok(reply)
    }

    /// Run the one action `path` names.
    /// The answer to a call that did not run to its end: held for the person, who allows it
    /// or not in their tab (a watch is told so at once, the typed caller is answered pending,
    /// and the same id answers how it ended once they did), or refused.
    fn not_done(
        &self,
        failure: Failure,
        path: &str,
        asked: Option<&str>,
        structured: bool,
    ) -> Result<Reply, Failure> {
        let id = asked.unwrap_or_default();
        // Asked again under the same id, a call that went unanswered is answered by what it
        // did: a typed caller is handed that id, as a pending answer hands it.
        if structured && asked.is_some() && answer::asks_again(&failure) {
            self.invocations_moved();
            let mut reply = Reply::failed(String::new());
            reply.structured = Some(answer::refused_under(&failure, id, true));
            return Ok(reply);
        }
        if !(path.contains('#') && super::confirm::needs_the_person(&failure)) {
            self.invocations_moved();
            return Err(failure);
        }
        self.invocations_moved();
        if !structured {
            return Err(failure);
        }
        let mut reply = Reply::ok(String::from(failure));
        reply.progress = ToolProgress::Incomplete;
        reply.structured = Some(json!({
            "status": "pending",
            "invocation_id": id,
            "path": path,
            "ask": {"invocation_id": id},
        }));
        Ok(reply)
    }

    async fn do_one(
        &self,
        path: &str,
        arguments: serde_json::Map<String, Value>,
        invocation: Option<String>,
        wait_ms: Option<u64>,
        structured: bool,
    ) -> Result<Reply, Failure> {
        Box::pin(self.do_one_tracked(path, arguments, invocation, wait_ms, structured))
            .await
            .map(|(reply, _)| reply)
    }

    async fn do_one_tracked(
        &self,
        path: &str,
        arguments: serde_json::Map<String, Value>,
        invocation: Option<String>,
        wait_ms: Option<u64>,
        structured: bool,
    ) -> Result<(Reply, chain::StepOutput), Failure> {
        // Every call is an invocation of the session's own, named here when
        // the caller named none, so `tilo_status` and a watch know it too.
        let invocation =
            Some(invocation.unwrap_or_else(|| tilo_actions::InvocationId::new().0.to_string()));
        let asked = invocation.clone();
        self.invocations_moved();
        let answer = Box::pin(self.do_one_value(path, arguments, invocation, wait_ms)).await;
        let answer = match answer {
            Err(failure) => {
                return self
                    .not_done(failure, path, asked.as_deref(), structured)
                    .map(|reply| (reply, chain::StepOutput::default()));
            }
            Ok(answer) => answer,
        };
        match answer {
            Done::Launched {
                value,
                mut reply,
                not_shown,
                opened_path,
            } => {
                self.invocations_moved();
                if not_shown.is_some()
                    || value.pointer("/opened/error").is_some_and(Value::is_string)
                {
                    reply.progress = ToolProgress::Incomplete;
                }
                let mut shown = self.opened_link(&value).await;
                shown.not_shown = not_shown.map(|failure| *failure);
                let typed = structured.then(|| answer_of(&value));
                reply.structured = link::linked(&mut reply, typed, shown);
                let output = chain::StepOutput {
                    advice: None,
                    completed: None,
                    path: opened_path,
                    created: None,
                    resource: None,
                    value: value.pointer("/update/output/value").cloned(),
                };
                Ok((reply, output))
            }
            Done::Invoked {
                value,
                path,
                descriptor,
                provider,
                app_id,
            } => {
                Box::pin(self.finish_invoked_step(
                    asked.as_deref(),
                    value,
                    path,
                    &descriptor,
                    (&provider, &app_id),
                    structured,
                ))
                .await
            }
        }
    }

    async fn finish_invoked_step(
        &self,
        asked: Option<&str>,
        value: Value,
        path: String,
        descriptor: &tilo_actions::ActionDescriptor,
        (provider, app_id): (&str, &str),
        structured: bool,
    ) -> Result<(Reply, chain::StepOutput), Failure> {
        let mut reply = outcome(&value);
        if reply.failed && reply.text.contains("invalid_arguments") {
            let _ = write!(
                reply.text,
                "\n{}",
                render::action_page(&path, descriptor, None)
            );
        }
        let mut reads = serde_json::Map::new();
        for read_path in answer::answered_resources(&value) {
            let args = ReadArgs {
                path: Some(read_path.clone()),
                paths: None,
                cursor: None,
                max_chars: None,
            };
            let read = match Box::pin(self.agent_read(args, structured)).await {
                Ok(read) => read,
                Err(failure) => Reply::failed(failure.message),
            };
            let _ = write!(reply.text, "\n{read_path}:\n{}", read.text);
            reads.insert(
                read_path,
                read.structured
                    .unwrap_or_else(|| json!({"error": read.text})),
            );
        }
        self.invocations_moved();
        let shown = self
            .invoked_link(asked, &value, (provider, app_id), descriptor)
            .await;
        link::tell(&mut reply, &shown);
        if structured {
            let mut typed = answer_of(&value);
            link::put(&mut typed, shown);
            if let Some(fields) = typed.as_object_mut() {
                if !reads.is_empty() {
                    fields.insert("read".into(), Value::Object(reads));
                }
                fields.insert(
                    "path".into(),
                    json!(format!("{path}#{}", descriptor.address.action)),
                );
                if reply.failed {
                    fields.insert(
                        "action".into(),
                        json!(tilo_actions::tree::action_row(descriptor)),
                    );
                    if let Some(error) = fields.get_mut("error").and_then(Value::as_object_mut) {
                        let hint = json!(format!("tilo_ls {path} lists its parameters"));
                        if let Some(hints) = error
                            .entry("next_steps")
                            .or_insert_with(|| json!([]))
                            .as_array_mut()
                            && !hints.contains(&hint)
                        {
                            hints.push(hint);
                        }
                    }
                }
            }
            reply.structured = Some(typed);
        }
        let mut output = invoked_step_output(&value, path, descriptor, reply.failed);
        if !reply.failed
            && value.pointer("/update/state").and_then(Value::as_str) == Some("succeeded")
            && let Some(expected) = asked
            && value.get("invocation_id").and_then(Value::as_str) == Some(expected)
        {
            output.completed = invocation_id(expected).ok();
        }
        Ok((reply, output))
    }
}

fn invoked_step_output(
    value: &Value,
    path: String,
    descriptor: &tilo_actions::ActionDescriptor,
    failed: bool,
) -> chain::StepOutput {
    let created_resource = (!failed && descriptor.contract.kind != tilo_actions::ActionKind::Read)
        .then(|| {
            value
                .pointer("/update/output/resources")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(Value::as_str)
                .find(|r| {
                    !r.is_empty()
                        && *r != descriptor.address.resource
                        && tilo_actions::content_hash(r).is_none()
                })
                .map(str::to_owned)
        })
        .flatten();
    let created = created_resource.as_ref().map(|r| {
        format!(
            "{}/{}",
            path.split('/').next().unwrap_or(path.as_str()),
            path_name(r)
        )
    });
    chain::StepOutput {
        advice: (value.pointer("/update/state").and_then(Value::as_str) == Some("failed")
            && value.pointer("/update/error/code").and_then(Value::as_str)
                == Some("invalid_arguments"))
        .then_some("Check the failed step’s parameters before making changes."),
        completed: None,
        path: Some(path),
        created,
        resource: created_resource,
        value: value.pointer("/update/output/value").cloned(),
    }
}

impl<H: ActionProvider + Send + Sync + 'static> McpServer<H> {
    /// Whether `action` at `parsed` opens the workspace's shell on a terminal, which the device
    /// that serves the workspace answers at its Terminal record rather than the app: the Terminal
    /// package declares nothing of it, and the device judges it as reaching outside, so the
    /// person is asked first.
    pub(super) fn on_workspace_shell(parsed: &Address, action: &str) -> bool {
        action == OPEN_TERMINAL && below_app(parsed).is_empty() && names_terminal(&app_of(parsed))
    }

    /// The app `parsed` names and the provider its `action` runs in, and whether the path
    /// pinned it; `None` for starting the app itself ([`Self::launch`]).
    async fn acting_in(
        &self,
        parsed: &Address,
        action: &str,
        wait_ms: Option<u64>,
    ) -> Result<Option<(String, String, bool)>, String> {
        self.tree
            .acting_in(parsed, action, wait_ms)
            .await
            .map_err(|why| why.to_string())
    }

    /// Run the one action `path` names, answering what the host answered as it is.
    /// The program forms an app declares, when `parsed` names a segment by one.
    async fn forms_named(&self, parsed: &Address) -> Option<ProgramForms> {
        if below_app(parsed)
            .iter()
            .any(|segment| is_program_form(&segment.written()))
        {
            self.program_forms().await
        } else {
            None
        }
    }

    /// The action `action` on the resolved target, by its id, asked of the
    /// Resolve a whole path in the tree. A segment written the way a program types a type
    /// (`tasks.Task`) is read as that type first, by the names the task's programs give the
    /// types: only a segment written that way asks them, so a path of titles (`notes/Todo`)
    /// does not start a task's host to read a name already said.
    ///
    /// The resolution, or what the path names said instead (an app that is installed and not
    /// running); with it the forms it was read by (`None` when it was read plainly), so a
    /// caller that shows what it found names the type the same way without asking again.
    async fn resolve(
        &self,
        parsed: &Address,
    ) -> Result<(Result<Resolved, String>, Option<ProgramForms>), String> {
        let forms = self.forms_named(parsed).await;
        match self.tree.resolve(parsed, typed(forms.as_ref())).await {
            Ok((resolved, by_type)) => Ok((Ok(resolved), forms.filter(|_| by_type))),
            Err(note) if note.is_note() => Ok((Err(note.to_string()), None)),
            Err(other) => Err(other.into()),
        }
    }
}

/// `failure` as a typed caller is refused with it.
fn typed_refusal(failure: &Failure) -> super::Refused {
    super::Refused {
        error: answer::refused(failure, true)
            .get("error")
            .cloned()
            .unwrap_or_default(),
        action: None,
    }
}

/// `why` naming `code`, unless it already names the documented code it was
/// refused with.
fn refused_as(code: &str, why: String) -> String {
    if answer::coded(&why).0 == "failed" {
        format!("{code}: {why}")
    } else {
        why
    }
}

#[path = "mcp_agent_resolved.rs"]
pub(super) mod resolved;
#[path = "mcp_agent_unoffered.rs"]
mod unoffered;

/// The answer to a read of `resolved` when it publishes no read action: the actions it has, and
/// where to look inside it.
fn no_read_action(resolved: &Resolved) -> Reply {
    let mut text = format!(
        "{} has no read action; its actions: {}",
        resolved.path,
        list_names(
            &resolved
                .actions
                .iter()
                .map(|action| action.address.action.clone())
                .collect::<Vec<_>>()
        )
    );
    if !resolved.children.is_empty() {
        text.push_str("; tilo_ls lists what is inside");
    }
    Reply::failed(text)
}

#[cfg(test)]
#[path = "mcp_agent_tests.rs"]
mod tests;

/// Only the uninterrupted prefix has a known range. A launch or pending step ends it.
fn history(outputs: &[chain::StepOutput]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let count = outputs
        .iter()
        .map_while(|step| step.completed)
        .take_while(|id| seen.insert(*id))
        .count();
    let subject = match count {
        0 => return None,
        1 => "Step 1".to_owned(),
        n => format!("Steps 1–{n}"),
    };
    Some(format!(
        "{subject} completed. Check the current state before repeating any work."
    ))
}

/// The step's rendered hints can contain paths, handles and arbitrary provider data.
fn stopped(
    failed: Option<&Value>,
    index: usize,
    total: usize,
    advice: Option<&'static str>,
    guidance: Option<&str>,
) -> Value {
    let error = failed.and_then(|step| step.get("error"));
    let said = |field: &str| {
        error
            .and_then(|e| e.get(field)?.as_str())
            .unwrap_or_default()
    };
    let mut result = json!({
        "code": said("code"),
        "message": format!("stopped at {} of {total}: {}", index.saturating_add(1), said("message"))
    });
    let hints: Vec<_> = advice
        .into_iter()
        .chain(guidance)
        .map(Value::from)
        .collect();
    if !hints.is_empty()
        && let Some(fields) = result.as_object_mut()
    {
        fields.insert("next_steps".into(), Value::Array(hints));
    }
    result
}

/// The services of an app a listing could not read, a line each: what they offer is not in it.
fn unread_services(text: &mut String, unread: &[tilo_actions::tree::answers::UnreadService]) {
    for service in unread {
        let _ = write!(
            text,
            "\nthe app's service {} could not be read, so what it offers is not listed: {}",
            service.service, service.error
        );
    }
}
