//! Starting an app from a path: `notes#open` starts an installed app and says what is in it,
//! and `pdf-viewer#open content=…` opens a file the workspace holds in the app that opens it,
//! whether or not the app runs already.

use super::{ActionProvider, Addressed, McpServer, OneCall, Value, json};
use super::{Address, Done, LsArgs, Reply, app_names, app_of, below_app, outcome};
use std::fmt::Write as _;

impl<H: ActionProvider + Send + Sync + 'static> McpServer<H> {
    /// `notes#open` (or `notes#start`, without a window): start an installed app, then say
    /// what is in it.
    pub(super) async fn launch(
        &self,
        parsed: &Address,
        app_id: &str,
        action: &str,
        arguments: serde_json::Map<String, Value>,
        invocation: Option<String>,
        wait_ms: Option<u64>,
    ) -> Result<(Value, Reply, Option<String>), String> {
        if !below_app(parsed).is_empty() || !tilo_actions::tree::starts_app(action) {
            return Err(tilo_actions::tree::Unresolved::NotRunning {
                name: app_of(parsed),
                opens: true,
            }
            .to_string());
        }
        let value = self
            .app_in_workspace(app_id, action, arguments, invocation, wait_ms)
            .await?;
        if outcome(&value).failed {
            let reply = outcome(&value);
            return Ok((value, reply, None));
        }
        let (reply, opened_path) = self.opened_reply(app_id, &value).await;
        Ok((value, reply, opened_path))
    }

    /// [`Self::launch`] as a call's answer: `pdf-viewer#open content=…` opens a file, running or not.
    pub(super) async fn launched(
        &self,
        (parsed, app_id, action): (&Address, &str, &str),
        arguments: serde_json::Map<String, Value>,
        invocation: Option<String>,
        wait_ms: Option<u64>,
    ) -> Result<Done, super::Failure> {
        let (value, reply, opened_path) =
            Box::pin(self.launch(parsed, app_id, action, arguments, invocation, wait_ms)).await?;
        // `open` puts the app's window in front of the person, on the document it opened; `start`
        // starts it without one. Starting the app is the workspace's open; the window is the
        // layout's, asked for here as for an app that is up already ([`Self::running`]): where the
        // serving device holds no layout, that ask is what the person's page places. A window that
        // cannot be put there is said beside what the open did.
        let not_shown = if action == tilo_actions::remote::APPLICATION_OPEN_ACTION && !reply.failed
        {
            let opened = value
                .pointer("/update/output/value/provider")
                .and_then(Value::as_str)
                .unwrap_or_default();
            self.show(opened, app_id).await.err()
        } else {
            None
        };
        Ok(Done::Launched {
            value,
            reply,
            not_shown: not_shown.map(Box::new),
            opened_path,
        })
    }

    /// Do the one action `path` names. One of Files' verbs on the workspace's own folder
    /// ([`Tree::folder_target`](tilo_actions::tree::Tree::folder_target)) starts no app: a read is
    /// asked of the workspace, a put or a change of the device that keeps the tree. Every other action is done in the app that
    /// offers it. A file read by its bare name is first the entry Files shows by that name where
    /// the agent acts ([`Self::read_where_shown`]).
    pub(super) async fn do_one_value(
        &self,
        path: &str,
        arguments: serde_json::Map<String, Value>,
        invocation: Option<String>,
        wait_ms: Option<u64>,
    ) -> Result<Done, super::Failure> {
        // The workspace's search, which no app offers: answered by the host's search, each hit
        // named by the path the next call takes.
        if path.trim().split_once('#')
            == Some((
                tilo_workspace_records::search::RESOURCE,
                tilo_workspace_records::search::SearchAction::FIND.id(),
            ))
        {
            let args: super::FindArgs =
                serde_json::from_value(Value::Object(arguments)).map_err(|error| {
                    format!(
                        "invalid_arguments: search#find takes `query`, `app` and `limit`: {error}"
                    )
                })?;
            let mut reply = Box::pin(self.agent_find(args, true)).await?;
            let found = reply.structured.take();
            let value = json!({"update": {"state": "succeeded", "output": {"value": found}}});
            return Ok(Done::Launched {
                value,
                reply,
                not_shown: None,
                opened_path: None,
            });
        }
        // Only a path that begins with Files' name is read here before it is read where it acts.
        let app = path.split(['#', '/']).next().unwrap_or_default().trim();
        if tilo_actions::tree::names_files(app)
            && let Ok(parsed) = Address::parse(path)
            && let Some(action) = parsed.action.as_deref()
            && let Some(target) = self.tree.folder_target(&parsed, action, &arguments)
        {
            if reads_by_bare_name(action, &arguments)
                && let Some(read) = self.read_where_shown(path, &arguments, wait_ms).await
            {
                return read;
            }
            let workspace =
                target.provider == tilo_actions::remote::workspace_provider(&self.workspace);
            let value = Box::pin(self.invoke_one(OneCall {
                provider: Addressed {
                    provider: target.provider,
                    app_id: None,
                },
                workspace,
                revision: None,
                resource: target.address.resource,
                action: target.address.action,
                arguments,
                invocation_id: invocation,
                wait_ms,
            }))
            .await
            .map_err(String::from)?;
            let reply = outcome(&value);
            return Ok(Done::Launched {
                value,
                reply,
                not_shown: None,
                opened_path: None,
            });
        }
        Box::pin(self.do_in_app(path, arguments, invocation, wait_ms)).await
    }

    /// The read of a file named by its bare name, done by Files where the agent acts, when
    /// Files is started there and shows an entry by that name: an agent that sees a folder in
    /// Files on its device and names one of its entries means that entry, as it did before a
    /// workspace's own folder was read by a path. `None` where nothing of Files is started (a
    /// turn on a server), or where the folder it shows holds no such entry: the name is then
    /// a path in the workspace's own folder. What Files refuses for another reason (a file
    /// that is no text) is its answer.
    async fn read_where_shown(
        &self,
        path: &str,
        arguments: &serde_json::Map<String, Value>,
        wait_ms: Option<u64>,
    ) -> Option<Result<Done, super::Failure>> {
        let (_, started) = self.tree.providers().await.ok()?;
        // An app's own instance is named by its number; what a holder serves of the
        // workspace's documents is not Files showing a folder.
        let shows = started.iter().any(|(provider, app)| {
            provider.parse::<u64>().is_ok()
                && app["app_id"].as_str() == Some(fs_protocol::tree::FILES_APP)
        });
        if !shows {
            return None;
        }
        let read = Box::pin(self.do_in_app(path, arguments.clone(), None, wait_ms)).await;
        let said = match &read {
            Ok(Done::Invoked { value, .. } | Done::Launched { value, .. }) => outcome(value).text,
            Err(failure) => failure.message.clone(),
        };
        (!said.contains(NOT_SHOWN)).then_some(read)
    }

    /// `action` (`open` or `start`) of the app `resolved` names, which runs already: it is there,
    /// and what is in it. Running is not shown: `open` asks for the app's window on the person's
    /// shell, or brings the one there into view, and says why beside what it did when neither
    /// can be done.
    pub(super) async fn running(
        &self,
        provider: &str,
        app_id: &str,
        action: &str,
    ) -> Result<Done, super::Failure> {
        let not_shown = if action == tilo_actions::remote::APPLICATION_OPEN_ACTION {
            self.show(provider, app_id).await.err()
        } else {
            None
        };
        // What is in the window it answered with: the record the workspace lists
        // it on, so a caller opening an app that runs learns the window it
        // attached to and the record that window shows, as the open that made
        // it said.
        let record = self.listed_record(provider).await;
        let value = match record {
            Some(record) => json!({"update": {
                "state": "succeeded",
                "output": {"value": {
                    "provider": app_id,
                    "record": record,
                }},
            }}),
            None => json!({"update": {"state": "succeeded", "output": {}}}),
        };
        let (reply, opened_path) = self.opened_reply(app_id, &value).await;
        Ok(Done::Launched {
            value,
            reply,
            not_shown: not_shown.map(Box::new),
            opened_path,
        })
    }

    /// The record the workspace lists `provider` on, the latest one it answers for: what a
    /// window, or the app's records a device serves under the app's id, shows.
    pub(crate) async fn listed_record(&self, provider: &str) -> Option<String> {
        let (_, listed) = self.tree.providers().await.ok()?;
        listed
            .into_iter()
            .rev()
            .find(|(listed, _)| listed == provider)?
            .1
            .get("document_id")
            .and_then(Value::as_str)
            .filter(|record| !record.is_empty())
            .map(str::to_owned)
    }

    /// What starting `app_id` answers once it runs: that it does, what is in it, and the
    /// opened path for step chaining.
    pub(super) async fn opened_reply(
        &self,
        app_id: &str,
        value: &Value,
    ) -> (Reply, Option<String>) {
        let mut reply = outcome(value);
        let name = app_names(&[app_id.to_owned()]).join("");
        reply.text = format!("ok: {name} is running");
        // A file opened in it: the record it is in, as a path addresses it.
        let opened =
            (value.pointer("/update/output/value")).filter(|it| it.get("action").is_some());
        let pinned = opened
            .and_then(|opened| opened["provider"].as_str())
            .filter(|provider| !provider.is_empty())
            .map(|provider| format!("{name}@{provider}"));
        if let Some(ref target) = pinned {
            reply.text = format!("ok: opened in {target}");
        }
        if let Some(error) = value.pointer("/opened/error").and_then(Value::as_str) {
            let _ = write!(reply.text, "\nnot opened: {error}");
        }
        let ls_path = pinned.unwrap_or_else(|| name.clone());
        let opened_path = Some(ls_path.clone());
        if let Ok(listing) = self
            .agent_ls(
                LsArgs {
                    path: Some(ls_path),
                    ..LsArgs::default()
                },
                false,
            )
            .await
        {
            // An app that opened on the person's shell but publishes nothing an
            // agent lists (yet) is not answered as both running and not.
            if listing.text.starts_with(
                &tilo_actions::tree::Unresolved::NotRunning {
                    name: name.clone(),
                    opens: true,
                }
                .to_string(),
            ) {
                if reply.text.ends_with("is running") {
                    reply.text = format!(
                        "ok: {name} opened on the person's shell; it lists nothing to agents"
                    );
                }
                return (reply, opened_path);
            }
            reply.text.push('\n');
            reply.text.push_str(&listing.text);
        }
        (reply, opened_path)
    }

    /// The workspace's `action` (its `open` or its `start`) of the app `app_id`, with
    /// `arguments` for the files it opens there: the workspace's answer, which names the
    /// instance it started at [`super::OPENED_PEER`].
    pub(super) async fn app_in_workspace(
        &self,
        app_id: &str,
        action: &str,
        arguments: serde_json::Map<String, Value>,
        invocation: Option<String>,
        wait_ms: Option<u64>,
    ) -> Result<Value, String> {
        Box::pin(self.invoke_one(OneCall {
            provider: Addressed {
                provider: tilo_actions::remote::workspace_provider(&self.workspace),
                app_id: None,
            },
            workspace: true,
            revision: None,
            resource: format!(
                "{}{app_id}",
                tilo_actions::remote::APPLICATION_RESOURCE_PREFIX
            ),
            action: action.to_owned(),
            arguments,
            invocation_id: invocation,
            wait_ms,
        }))
        .await
        .map_err(String::from)
    }
}

/// What Files says of a name that is neither an absolute path nor an entry of the folder it
/// shows (`FilesState::named_file` in the Files app): by these words a bare name it does not
/// show is known, and is then read as a path in the workspace's own folder.
const NOT_SHOWN: &str = "an entry of the folder shown";

/// Whether `action` with `arguments` reads a file named by its bare name, with no folder
/// before it: as much the name of an entry of the folder Files shows as a path in the
/// workspace's own folder.
fn reads_by_bare_name(action: &str, arguments: &serde_json::Map<String, Value>) -> bool {
    action == fs_protocol::tree::READ_TEXT
        && arguments
            .get("file")
            .and_then(Value::as_str)
            .is_some_and(|file| !file.trim().is_empty() && !file.contains('/'))
}
