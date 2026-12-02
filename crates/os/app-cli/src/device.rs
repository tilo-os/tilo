//! How a program of the person's (`app`) asks this computer's daemon for a
//! change over its native endpoint: an app installed, updated, kept or removed is the action of
//! the workspace's tree (`workspace/apps…`), whose every device then follows it, and a package
//! file it names is handed to the workspace first. So a change from a terminal is the same
//! action, admitted the same way, as one from an agent or another device.
//!
//! The change is made in the workspace the person named ([`act_in`], [`WORKSPACE_ENV`]), over
//! the daemon's action wire, which reaches every workspace this computer holds for them: a
//! company's workspace is changed whatever stands with the computer's own. With none named it
//! is made over the same wire in the workspace this account enters, the one `tilo do` acts in:
//! the daemon admits that connection as the person themselves, where its MCP endpoint admits one
//! as the person's agent, whose grants do not reach the workspace's apps.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Map, Value, json};
use tilo_action_line::LineClient;
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, ContentPut as _, InvokeArgument, InvokeRequest,
    MAX_REMOTE_WAIT, Pending, ReceiptStatus, RemoteActionTarget, UpdateMark,
};
use tilo_actions::{ActionAddress, InvocationId, InvocationUpdate};

/// The variable naming the workspace, by its id, a change from a terminal is made in: `tilo -w
/// <workspace> app …` hands it on, and `app --workspace` sets it
/// for their own process.
pub const WORKSPACE_ENV: &str = "TILO_APP_WORKSPACE";

/// The workspace this process's changes are made in, once named ([`act_in`]).
static NAMED: OnceLock<Option<String>> = OnceLock::new();

/// Make this process's changes in `workspace` (its id), or, with none, in the one
/// [`WORKSPACE_ENV`] names, else the daemon's own. The first naming holds.
pub fn act_in(workspace: Option<String>) {
    let _ = NAMED.set(workspace.or_else(from_env));
}

fn from_env() -> Option<String> {
    std::env::var(WORKSPACE_ENV)
        .ok()
        .map(|named| named.trim().to_owned())
        .filter(|named| !named.is_empty())
}

/// The workspace this process's changes are made in, when one was named.
pub(crate) fn named() -> Option<&'static str> {
    NAMED.get_or_init(from_env).as_deref()
}

/// How long a change may take before its caller stops waiting: a runtime built, a registry
/// fetched.
pub const CHANGE_WAIT_MS: u64 = 30 * 60 * 1000;

/// The most bytes one step of a put carries.
const PUT_CHUNK: usize = 512 * 1024;

/// The workspace's install of the package file at `file`, put first: the version it is, bound
/// to its package root, its publisher and its surface, kept at that version when `pinned`.
///
/// A file a person was handed installs as an ordinary package, whoever signed it: the sandbox
/// and the surface it signed bound it, and it keeps only its own records. Only a `tilolang run`
/// swap installs a development build, through the device's own path.
///
/// # Errors
/// The file is no signed package, the daemon could not be reached, or the workspace refused.
pub fn install_file(file: &Path, pinned: bool) -> Result<Value, String> {
    let bytes = std::fs::read(file).map_err(|error| format!("{}: {error}", file.display()))?;
    install_package(&bytes, &file.display().to_string(), pinned)
}

/// The workspace's install of a package whose bytes are already in hand, as
/// [`install_file`] installs one: `name` is what a refusal calls it. An app that
/// was handed the bytes (the Store's reviewed package) installs them without
/// staging a file of its own, which a sandbox with no writable directory could
/// not do.
///
/// # Errors
/// The bytes are no signed package, the daemon could not be reached, or the
/// workspace refused.
pub fn install_package(bytes: &[u8], name: &str, pinned: bool) -> Result<Value, String> {
    let tapp = tilo_app_package::tapp::read(bytes, &mut tilo_app_package::blobs::DiscardBlobs)
        .map_err(|error| format!("{name}: {error}"))?;
    if tapp.meta.root.signature.is_none() {
        return Err(tilo_app_package::UNSIGNED_REFUSAL_KEY.to_owned());
    }
    if !tilo_app_package::signature_is_own(&tapp.meta) {
        return Err(tilo_app_package::SIGNATURE_REFUSAL_KEY.to_owned());
    }
    let surface = app_registry::publisher::entry::surface_hex(bytes)
        .map_err(|error| format!("{name}: {error:#}"))?;
    let manifest = &tapp.meta.manifest.package;
    let mut daemon = Daemon::reach()?;
    let hash = daemon.upload_app_file(bytes)?;
    let installed = daemon.workspace(
        "workspace/apps#install",
        &json!({
            "app": manifest.id,
            "version": manifest.version,
            "surface": surface,
            "package": hex::encode(tapp.meta.id.0),
            "publisher": hex::encode(tapp.meta.root.publisher_identity),
            "file": hash,
        }),
    )?;
    if pinned {
        daemon.workspace("workspace/apps#pin", &json!({ "app": manifest.id }))?;
    }
    Ok(installed)
}

/// The workspace's install of a version a registry offers (`release`: its `app`, `version`,
/// `surface`, `package` and `publisher`), with no file: every device fetches it from the
/// registries.
///
/// # Errors
/// The daemon could not be reached, or the workspace refused.
pub fn install_offered(release: &Value) -> Result<Value, String> {
    Daemon::reach()?.workspace("workspace/apps#install", release)
}

/// The version a registry offers, as the workspace's install names it: no file, so every
/// device fetches it from the registries and checks it against this.
#[must_use]
pub fn release_of(offer: &crate::CatalogueApp) -> Value {
    release(
        &offer.package_id,
        &offer.version,
        &offer.tapp_surface_hex,
        &offer.tapp_root_hash_hex,
        &offer.publisher_pubkey_hex,
    )
}

/// A version as the workspace's install and update name it, no file: every device fetches it
/// from the registries and checks it against `package` and `publisher`, a package that
/// publishes none being signed with no `surface`.
#[must_use]
pub fn release(app: &str, version: &str, surface: &str, package: &str, publisher: &str) -> Value {
    json!({
        "app": app,
        "version": version,
        "surface": surface,
        "package": package,
        "publisher": publisher,
    })
}

/// The workspace's update of `app` to the newest version the enabled registries offer that
/// `requirement` (a semver requirement) allows.
///
/// # Errors
/// No registry offers such a version, the daemon could not be reached, or the workspace
/// refused.
pub fn update_offered(app: &str, requirement: Option<&str>) -> Result<Value, String> {
    let requirement = requirement
        .map(semver::VersionReq::parse)
        .transpose()
        .map_err(|error| format!("{error}"))?;
    let newest = crate::all_offers()
        .apps
        .into_iter()
        .filter(|offer| offer.package_id == app)
        .filter_map(|offer| Some((semver::Version::parse(&offer.version).ok()?, offer)))
        .filter(|(version, _)| {
            requirement
                .as_ref()
                .is_none_or(|wanted| wanted.matches(version))
        })
        .max_by(|(left, _), (right, _)| left.cmp(right))
        .map(|(_, offer)| offer)
        .ok_or_else(|| format!("no repository offers a version of {app} to update to"))?;
    install_offered(&release_of(&newest))
}

/// The versions of `app` the workspace ran before the one it runs, the most recent first, as its
/// record's history keeps them (`workspace/apps#earlier`).
///
/// # Errors
/// The daemon could not be reached, or the workspace refused.
pub fn earlier_versions(app: &str) -> Result<Vec<Value>, String> {
    let answer = on_app(app, "earlier")?;
    Ok(answer
        .get("releases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// Ask `action` (`uninstall`, `pin`, `unpin`, `earlier`) of the workspace's apps for `app`.
///
/// # Errors
/// The daemon could not be reached, or the workspace refused.
pub fn on_app(app: &str, action: &str) -> Result<Value, String> {
    Daemon::reach()?.workspace(&format!("workspace/apps#{action}"), &json!({ "app": app }))
}

/// The workspace's registry action `action` (`registry.list`, `registry.add`,
/// `registry.remove`, `registry.enable`, `registry.disable`, `registry.channel`) with
/// `arguments`: the registries a workspace fetches apps from are its records, and every device
/// asks the daemon for them rather than keeping a list of its own.
///
/// # Errors
/// `action` is no registry action, the daemon could not be reached, or the workspace refused.
pub fn registries(action: &str, arguments: &Value) -> Result<Value, String> {
    let verb = action.strip_prefix("registry.").filter(|verb| {
        matches!(
            *verb,
            "list" | "add" | "remove" | "enable" | "disable" | "channel"
        )
    });
    let verb = verb.ok_or_else(|| format!("{action} is no registry action"))?;
    Daemon::reach()?.workspace(&format!("workspace/registries#{verb}"), arguments)
}

/// The connection to the daemon serving `socket`, or what to tell the person when none does.
///
/// # Errors
/// No daemon answers on `socket`.
fn stream_at(socket: &Path) -> Result<tilo_files::native::socket::Stream, String> {
    tilo_files::native::socket::connect(socket).map_err(|error| {
        format!(
            "Tilo's background service isn't answering on this computer ({}: {error}): \
             changes to what it runs go through it. Run `tilo status` to see how it \
             stands. An image build writes its store with `--offline-store DIR` instead",
            socket.display()
        )
    })
}

/// The action wire to the daemon serving `socket`: what a change from this computer's own
/// account asks it over, so the daemon decides it as that person's own call and never as an
/// agent's.
///
/// # Errors
/// No daemon answers on `socket`.
pub fn line_at(socket: &Path) -> Result<tilo_action_line::LineClient, String> {
    let stream = stream_at(socket)?;
    tilo_action_line::LineClient::of_stream(stream).map_err(|error| error.to_string())
}

/// The action wire to this computer's daemon ([`line_at`] at its socket).
///
/// # Errors
/// No daemon answers on this computer.
pub fn line() -> Result<tilo_action_line::LineClient, String> {
    line_at(&tilo_machine::daemon_native()?)
}

/// The workspace this account enters on the daemon at `socket`, the one a change from this
/// computer's own account is made in when it names none: where its person's device enters
/// (`account#who`), else, on a computer whose daemon founded a workspace and serves no sign-in
/// yet, the first it lists.
///
/// # Errors
/// The daemon could not be asked, or serves this account no workspace.
fn entered(socket: &Path, line: &LineClient) -> Result<String, String> {
    let mut asking = stream_at(socket)?;
    // A daemon that takes the connection but never says whose it is would hold the change
    // forever: it is given the time a daemon answers in, then said.
    asking
        .set_read_timeout(Some(ACCOUNT_WAIT))
        .map_err(|error| format!("the daemon: {error}"))?;
    writeln!(asking, "{}", json!({"native": "account#who"}))
        .map_err(|error| format!("the daemon: {error}"))?;
    let mut answer = String::new();
    BufReader::new(asking.take(1 << 20))
        .read_line(&mut answer)
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => format!(
                "Tilo's background service took the connection on {} but did not say which \
                 workspace this computer enters within {} s. Run `tilo status` to see how it \
                 stands",
                socket.display(),
                ACCOUNT_WAIT.as_secs()
            ),
            _ => format!("the daemon: {error}"),
        })?;
    let who: Value = serde_json::from_str(&answer)
        .map_err(|error| format!("the daemon answered no account: {error}"))?;
    if let Some(home) = who.pointer("/home/workspace").and_then(Value::as_str) {
        return Ok(home.to_owned());
    }
    let listed = Wire::of(line.clone()).invoke(
        &RemoteActionTarget {
            provider: ACCOUNT_PROVIDER.to_owned(),
            address: ActionAddress::new(ACCOUNT_WORKSPACES, "list"),
        },
        Map::new(),
    )?;
    listed
        .pointer("/workspaces/0/id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            "This computer is in no workspace, and an app is installed in one: log it in first \
             (`tilo login`)."
                .to_owned()
        })
}

/// The account's own actions on this computer, and the list of its workspaces among them.
const ACCOUNT_PROVIDER: &str = "tilo.account";
const ACCOUNT_WORKSPACES: &str = "account/workspaces";

/// How long the daemon is given to say which workspace this account enters: it reads that from
/// what it holds, so a daemon that is up answers in well under this.
const ACCOUNT_WAIT: Duration = Duration::from_secs(30);

/// One connection to the daemon's native endpoint: its action wire, in the workspace the person
/// named or else the one this account enters, and its MCP session for the daemon's own tools.
pub struct Daemon {
    /// Where the daemon answers, and its MCP session there, once a call opened it.
    socket: std::path::PathBuf,
    mcp: Option<(
        BufReader<tilo_files::native::socket::Stream>,
        tilo_files::native::socket::Stream,
    )>,
    id: u64,
    /// The action wire, in the workspace its changes are made in.
    wire: Option<Wire>,
    /// Whether the wire is the line this process's own app was handed, which its calls go over
    /// without reaching a socket.
    by_line: bool,
}

/// The bytes of a package file one `upload` piece carries.
const UPLOAD_PIECE: usize = 256 * 1024;

impl Daemon {
    /// A connection to this computer's daemon: over the line the device handed this process when
    /// it runs an app's own instances, else over its native endpoint.
    /// # Errors
    /// No daemon answers on this computer, or this process's app has no call its change continues.
    pub fn reach() -> Result<Self, String> {
        if let Some(line) = tilo_action_line::own_line() {
            // An app's own process changes what the device runs as a call of its own: a change it
            // asks for outside one is refused, not made the app's.
            let Some(asked) = tilo_action_line::continues_now() else {
                return Err(
                    "An app changes what this computer runs only as part of a call: start it \
                     from the app's own window."
                        .to_owned(),
                );
            };
            return Ok(Self::over_line(line.clone(), &asked));
        }
        let socket = tilo_machine::daemon_native()?;
        Self::at(&socket)
    }

    /// A connection over the line this process was handed, its calls continuing `asked`: the one
    /// way an app's own process reaches the device.
    fn over_line(line: LineClient, asked: &tilo_action_line::Continues) -> Self {
        Self {
            socket: std::path::PathBuf::new(),
            mcp: None,
            id: 0,
            wire: Some(Wire::continuing(line, &asked.workspace, asked.invocation)),
            by_line: true,
        }
    }

    /// A connection to the daemon serving `socket`: this computer's own, or one a program names
    /// (a runtime's profile, a test's).
    ///
    /// # Errors
    /// No daemon answers on `socket`.
    pub fn at(socket: &Path) -> Result<Self, String> {
        let line = line_at(socket)?;
        let workspace = match named() {
            Some(workspace) => workspace.to_owned(),
            None => entered(socket, &line)?,
        };
        Ok(Self {
            socket: socket.to_owned(),
            mcp: None,
            id: 0,
            wire: Some(Wire::in_workspace(line, &workspace)),
            by_line: false,
        })
    }

    /// An MCP session with the daemon on `socket`.
    fn session(
        socket: &Path,
    ) -> Result<
        (
            BufReader<tilo_files::native::socket::Stream>,
            tilo_files::native::socket::Stream,
        ),
        String,
    > {
        let stream = stream_at(socket)?;
        let reader = BufReader::new(stream.try_clone().map_err(|error| error.to_string())?);
        Ok((reader, stream))
    }

    /// Ask `path` (`workspace/<resource>#<action>`) of the workspace the person named, else of
    /// the daemon's own.
    ///
    /// # Errors
    /// The workspace refused, or this computer is logged in to none.
    pub fn workspace(&mut self, path: &str, arguments: &Value) -> Result<Value, String> {
        self.wire
            .as_ref()
            .ok_or("this connection holds no action wire")?
            .workspace(path, arguments)
    }

    /// Hand the package `bytes` to the workspace in the pieces it takes: their BLAKE3, which
    /// an install names as the version's file.
    fn upload_app_file(&mut self, bytes: &[u8]) -> Result<String, String> {
        let hash = blake3::hash(bytes).to_hex().to_string();
        let total = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let mut offset = 0_u64;
        for piece in bytes.chunks(UPLOAD_PIECE) {
            self.workspace(
                "workspace/apps#upload",
                &json!({"file": hash, "offset": offset, "total": total, "data": hex::encode(piece)}),
            )?;
            offset = offset.saturating_add(u64::try_from(piece.len()).unwrap_or(u64::MAX));
        }
        Ok(hash)
    }

    /// Call the tool `tool`: its answer, or what it failed with.
    ///
    /// # Errors
    /// The tool failed, or the daemon answered no MCP.
    pub fn call(&mut self, tool: &str, arguments: &Value) -> Result<Value, String> {
        if self.by_line {
            // An app's line carries actions, not the daemon's tools: `tilo_do` names a workspace
            // action, which the line calls as the call the app's work continues.
            if tool != "tilo_do" {
                return Err(format!(
                    "`{tool}` is no action an app's own process asks the device for"
                ));
            }
            let path = arguments
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| "`tilo_do` names no action".to_owned())?;
            let args = arguments.get("args").cloned().unwrap_or(Value::Null);
            let wire = self.wire.as_ref().ok_or("this process holds no line")?;
            return wire.workspace(path, &args);
        }
        self.id = self.id.saturating_add(1);
        let request = json!({"jsonrpc": "2.0", "id": self.id, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}});
        if self.mcp.is_none() {
            self.mcp = Some(Self::session(&self.socket)?);
        }
        let (reader, writer) = self.mcp.as_mut().ok_or("no MCP session")?;
        writeln!(writer, "{request}").map_err(|error| format!("the daemon: {error}"))?;
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|error| format!("the daemon: {error}"))?;
        let reply: Value = serde_json::from_str(&line)
            .map_err(|error| format!("the daemon answered no MCP: {error}"))?;
        if let Some(error) = reply.get("error") {
            return Err(error
                .get("message")
                .and_then(Value::as_str)
                .map_or_else(|| error.to_string(), str::to_owned));
        }
        let result = reply.get("result").cloned().unwrap_or(Value::Null);
        let text = result
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        if result.get("isError") == Some(&Value::Bool(true)) {
            return Err(text);
        }
        Ok(result
            .get("structuredContent")
            .cloned()
            .or_else(|| serde_json::from_str(&text).ok())
            .unwrap_or(Value::String(text)))
    }

    /// Put the file at `path` into the device's content: its reference there.
    ///
    /// # Errors
    /// The file could not be read, or the daemon refused it.
    pub fn put(&mut self, path: &Path) -> Result<String, String> {
        let unreadable = |error: std::io::Error| format!("{}: {error}", path.display());
        let mut file = std::fs::File::open(path).map_err(unreadable)?;
        let size = file.metadata().map_err(unreadable)?.len();
        let begun = self.call("tilo_put_begin", &json!({"size": size}))?;
        let upload = begun
            .get("upload")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("the daemon began no upload: {begun}"))?;
        let mut hasher = blake3::Hasher::new();
        let mut offset = 0_u64;
        let mut chunk = vec![0_u8; PUT_CHUNK];
        loop {
            let read = file.read(&mut chunk).map_err(unreadable)?;
            let Some(bytes) = chunk.get(..read).filter(|bytes| !bytes.is_empty()) else {
                break;
            };
            hasher.update(bytes);
            self.call(
                "tilo_put_append",
                &json!({"upload": upload, "offset": offset,
                    "chunk": base64::engine::general_purpose::STANDARD.encode(bytes)}),
            )?;
            offset = offset.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        }
        self.call("tilo_put_finish", &json!({"upload": upload}))?;
        Ok(format!("tilo.content:{}", hasher.finalize().to_hex()))
    }
}

/// One connection to the daemon over its action wire, as this computer's own account: who a call
/// is, the daemon decides from the connection, and the workspace a call names is all a frame
/// carries of its caller.
pub struct Wire {
    line: LineClient,
    caller: Caller,
    /// The workspace its calls are made in; `None`: the daemon's own.
    workspace: Option<String>,
    /// The invocation its calls continue, when it is an app's own line: the call the work was
    /// asked by.
    serving: Option<InvocationId>,
}

impl Wire {
    /// The action wire `line`, its calls made in the daemon's own workspace.
    #[must_use]
    pub fn of(line: LineClient) -> Self {
        Self {
            line,
            caller: Caller::local_person(""),
            workspace: None,
            serving: None,
        }
    }

    /// The action wire `line`, its calls made in `workspace`.
    #[must_use]
    pub fn in_workspace(line: LineClient, workspace: &str) -> Self {
        Self {
            line,
            caller: Caller::local_person("")
                .in_workspace(workspace)
                .in_new_execution(),
            workspace: Some(workspace.to_owned()),
            serving: None,
        }
    }

    /// The line this process's own app was handed, its calls made in `workspace` as the
    /// continuation of `serving` when a call asked for them.
    #[must_use]
    pub fn continuing(line: LineClient, workspace: &str, serving: Option<InvocationId>) -> Self {
        Self {
            serving,
            ..Self::in_workspace(line, workspace)
        }
    }

    /// The line its calls go over.
    #[must_use]
    pub fn line(&self) -> &LineClient {
        &self.line
    }

    /// Who its calls are named as.
    #[must_use]
    pub fn caller(&self) -> &Caller {
        &self.caller
    }

    /// The workspace action `path` names (`workspace/<resource>#<action>`) with `arguments`, in
    /// the workspace these calls are made in, to its end: what it answered.
    ///
    /// # Errors
    /// `path` names no workspace action, no workspace was named, or the workspace refused or
    /// failed it.
    pub fn workspace(&self, path: &str, arguments: &Value) -> Result<Value, String> {
        let workspace = self
            .workspace
            .as_deref()
            .ok_or("a workspace's action is asked in the workspace it names")?;
        let (resource, action) = path
            .strip_prefix("workspace/")
            .and_then(|path| path.rsplit_once('#'))
            .ok_or_else(|| format!("{path} names no action of a workspace"))?;
        // A workspace's own actions are its governance provider's, each on the child of its tree
        // the path names (`apps`, `apps/<app>`, `trust`).
        let target = RemoteActionTarget {
            provider: tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER.to_owned(),
            address: ActionAddress::new(
                tilo_actions::remote::workspace_governance_child(workspace, Some(resource)),
                action,
            ),
        };
        let arguments = match arguments {
            Value::Object(arguments) => arguments.clone(),
            Value::Null => Map::new(),
            other => return Err(format!("{path} takes named arguments, not {other}")),
        };
        self.invoke(&target, arguments)
    }

    /// `target`'s action with `arguments`, to its end: the value it answered.
    ///
    /// # Errors
    /// The daemon refused the call, it failed or was stopped, or it did not end in time.
    pub fn invoke(
        &self,
        target: &RemoteActionTarget,
        arguments: Map<String, Value>,
    ) -> Result<Value, String> {
        let request = InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target: target.clone(),
            argument: InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: self.serving,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let id = request.invocation;
        let receipt = waited(self.line.invoke(&self.caller, request), CHANGE_WAIT)?;
        let deadline = Instant::now().checked_add(CHANGE_WAIT);
        let mut status = receipt.status;
        let mut seen = UpdateMark::Accepted;
        loop {
            match status {
                ReceiptStatus::Accepted => {}
                ReceiptStatus::Completed { output } => {
                    return Ok(output.value.unwrap_or_default());
                }
                ReceiptStatus::Failed { error } => {
                    return Err(format!("{}: {}", error.code, error.message));
                }
                ReceiptStatus::Rejected { error } => return Err(error.said()),
                ReceiptStatus::Cancelled { message } => {
                    return Err(message.unwrap_or_else(|| "the change was stopped".to_owned()));
                }
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return Err("the change did not finish in time".to_owned());
            }
            // The daemon answers once the change moves on, or after its longest wait: a change
            // that takes minutes is followed until it ends.
            match self.line.next_change(&self.caller, &id) {
                Some(moved) => {
                    let _ = moved.wait_timeout(MAX_REMOTE_WAIT);
                }
                None => std::thread::sleep(PAUSE),
            }
            let Some(state) = self.line.observe(&self.caller, &id) else {
                return Err("the daemon no longer keeps the change".to_owned());
            };
            let at = UpdateMark::of(&state.update);
            if at == seen {
                // A provider that answers at once leaves the wait nothing to wait for: the
                // change is followed at a pace rather than spun on.
                std::thread::sleep(PAUSE);
            }
            seen = at;
            status = match state.update {
                InvocationUpdate::Succeeded { output, .. } => ReceiptStatus::Completed { output },
                InvocationUpdate::Failed { error, .. } => ReceiptStatus::Failed { error },
                InvocationUpdate::Cancelled { message, .. } => ReceiptStatus::Cancelled { message },
                InvocationUpdate::Accepted { .. }
                | InvocationUpdate::Progress { .. }
                | InvocationUpdate::Item { .. } => ReceiptStatus::Accepted,
            };
        }
    }

    /// Put the file at `path` into the store the action `target` names reads from: its
    /// reference there.
    ///
    /// # Errors
    /// The file could not be read, or the daemon refused it.
    pub fn put(&self, path: &Path, target: &RemoteActionTarget) -> Result<String, String> {
        let unreadable = |error: std::io::Error| format!("{}: {error}", path.display());
        let mut file = std::fs::File::open(path).map_err(unreadable)?;
        let size = file.metadata().map_err(unreadable)?.len();
        let mut put = self
            .line
            .begin_put_for(size, Some(target.clone()))
            .map_err(|error| error.said())?;
        let mut offset = 0_u64;
        let mut piece = vec![0_u8; PUT_PIECE];
        loop {
            let read = file.read(&mut piece).map_err(unreadable)?;
            let Some(bytes) = piece.get(..read).filter(|bytes| !bytes.is_empty()) else {
                break;
            };
            put.append(offset, bytes).map_err(|error| error.said())?;
            offset = offset.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        }
        Box::new(put).finish().map_err(|error| error.said())
    }
}

/// How long a change made through the daemon may take to run.
const CHANGE_WAIT: Duration = Duration::from_millis(CHANGE_WAIT_MS);

/// The bytes of a package file one piece of a put over the action wire carries.
const PUT_PIECE: usize = 512 * 1024;

/// How long a change that has not moved on is left before it is looked at again.
const PAUSE: Duration = Duration::from_millis(100);

/// `pending`, waited for `within`.
///
/// # Errors
/// The daemon refused, or did not answer in time.
pub fn waited<T>(
    pending: Pending<Result<T, ActionCallError>>,
    within: Duration,
) -> Result<T, String> {
    match pending.wait_timeout(within) {
        Ok(Some(Ok(answer))) => Ok(answer),
        Ok(Some(Err(refused))) => Err(refused.said()),
        Ok(None) | Err(_) => Err("the daemon did not answer in time".to_owned()),
    }
}
