//! This computer's daemon, in the test's own process: the native endpoint a program of the
//! person's finds (`$XDG_RUNTIME_DIR/tilo/native.sock`), answering the MCP tools `app` calls it
//! with and the workspace actions it asks over the action wire, and making the package changes
//! they ask for the way the device's daemon does — through
//! `package_actions::apply` against this device's store. So a test runs `app install <file>` as
//! production runs it: the CLI over the socket to the daemon, never the installer in-process.
//!
//! What is not emulated: the workspace's tree. An install asks for `workspace/apps#install`, and
//! this device follows it at once instead of waiting for a workspace service to record it, which
//! is what the follower would do once its workspace named the version.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_cli::config::{ConfigError, RegistriesFile, RegistryConfig};
use package_actions::{Change, Entry, Replacement, SavedData, Target, Trust, Uploaded};
use serde_json::{Value, json};
use tilo_app_package::trust::{AttestorScope, RevokedKey, TrustedAttestor};
use tilo_app_package::version::ReleaseChannel;
use tilo_test_env::ScopedEnv;

/// This computer's daemon, listening on the native endpoint `env` names to the programs the test
/// starts.
pub(crate) struct Daemon {
    _runtime: tempfile::TempDir,
    _content: tempfile::TempDir,
    /// The runtime directory the test's programs find the daemon in, put back when it drops.
    _env: ScopedEnv,
    stop: Arc<AtomicBool>,
    accepting: Option<std::thread::JoinHandle<()>>,
    state: Arc<State>,
}

/// What the daemon keeps between calls: the store it changes, the content callers put first, and
/// the puts in flight.
struct State {
    store: PathBuf,
    content: PathBuf,
    uploads: Mutex<BTreeMap<String, Vec<u8>>>,
    puts: Mutex<BTreeMap<u64, Vec<u8>>>,
    next_put: AtomicU64,
    /// The releases each app ran, oldest first, as the workspace's record keeps them.
    history: Mutex<BTreeMap<String, Vec<Value>>>,
    /// Every install the workspace was asked for, with its arguments as they came.
    asked: Mutex<Vec<Value>>,
    /// Everything a caller asked of the daemon, in order: each tool by its name and each action
    /// by its path.
    calls: Mutex<Vec<String>>,
    /// A question the person was asked and has not answered, by its record: an answer to it
    /// (`<record>#resolve`) takes it.
    pending_ask: Mutex<Option<String>>,
}

impl Daemon {
    /// Start the daemon for the store at `store`, in a runtime directory this test's programs
    /// find it in.
    ///
    /// The socket lives in a short directory under the system's temporary directory: a Unix
    /// socket's path is bounded, and a run's temporary directory can be long.
    #[must_use]
    pub(crate) fn start(store: &Path) -> Self {
        Self::start_with(store, &[])
    }

    /// [`Self::start`], with `extra` in the test process's environment for the daemon's life:
    /// what decides the image's system store for the installs it makes in process.
    #[must_use]
    pub(crate) fn start_with(store: &Path, extra: &[(&str, &str)]) -> Self {
        let mut env = ScopedEnv::new();
        for (key, value) in extra {
            env.set(*key, *value);
        }
        let runtime = tempfile::Builder::new()
            .prefix("tl")
            .tempdir_in("/tmp")
            .or_else(|_| tempfile::Builder::new().prefix("tl").tempdir())
            .expect("a runtime directory");
        let sockets = runtime.path().join("tilo");
        std::fs::create_dir_all(&sockets).expect("the daemon's socket directory");
        std::fs::set_permissions(&sockets, std::fs::Permissions::from_mode(0o700))
            .expect("the daemon's socket directory is its own");
        env.set("XDG_RUNTIME_DIR", runtime.path());
        let listener = UnixListener::bind(sockets.join(tilo_machine::DAEMON_NATIVE))
            .expect("the daemon's native endpoint");
        listener
            .set_nonblocking(true)
            .expect("the endpoint accepts when it can");
        let content = tempfile::Builder::new()
            .prefix("tl-content")
            .tempdir()
            .expect("a content directory");
        let state = Arc::new(State {
            store: store.to_path_buf(),
            content: content.path().to_path_buf(),
            uploads: Mutex::new(BTreeMap::new()),
            puts: Mutex::new(BTreeMap::new()),
            next_put: AtomicU64::new(1),
            history: Mutex::new(BTreeMap::new()),
            asked: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
            pending_ask: Mutex::new(None),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let accepting = {
            let stop = Arc::clone(&stop);
            let state = Arc::clone(&state);
            std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let state = Arc::clone(&state);
                            std::thread::spawn(move || serve(stream, &state));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            })
        };
        Self {
            _runtime: runtime,
            _content: content,
            _env: env,
            stop,
            accepting: Some(accepting),
            state,
        }
    }

    /// Every install the workspace was asked for so far, with the arguments it was asked with.
    pub(crate) fn asked_installs(&self) -> Vec<Value> {
        self.state.asked.lock().expect("asked").clone()
    }

    /// Everything a caller asked of the daemon so far, in order: each tool by its name and each
    /// action by its path.
    pub(crate) fn calls(&self) -> Vec<String> {
        self.state.calls.lock().expect("calls").clone()
    }

    /// The person was asked `record` by something else, and has not answered it yet.
    pub(crate) fn ask_pending(&self, record: &str) {
        *self.state.pending_ask.lock().expect("pending ask") = Some(record.to_owned());
    }

    /// The question still waiting for the person's answer, if one does.
    pub(crate) fn still_asked(&self) -> Option<String> {
        self.state.pending_ask.lock().expect("pending ask").clone()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
    }
}

/// Answer one connection's requests, one JSON-RPC message a line.
fn serve(stream: UnixStream, state: &Arc<State>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else {
            return;
        };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if request.get("native").and_then(Value::as_str) == Some("account#who") {
            let who = json!({"device": "00".repeat(32), "home": {"workspace": OWN_WORKSPACE}});
            if writeln!(writer, "{who}").is_err() || writer.flush().is_err() {
                return;
            }
            continue;
        }
        if request.get("jsonrpc").is_none() {
            let Some(answered) = wire_answer(state, line.as_bytes()) else {
                continue;
            };
            if writeln!(writer, "{answered}").is_err() || writer.flush().is_err() {
                return;
            }
            continue;
        }
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let reply = answer(state, &request);
        let reply = match reply {
            Ok(value) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{"type": "text", "text": "done"}],
                    "structuredContent": value,
                    "isError": false,
                },
            }),
            Err(message) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{"type": "text", "text": message}],
                    "isError": true,
                },
            }),
        };
        if writeln!(writer, "{reply}").is_err() || writer.flush().is_err() {
            return;
        }
    }
}

/// The workspace this account enters (`account#who`): the one a change names when the person
/// names none, which this daemon serves.
pub(crate) const OWN_WORKSPACE: &str = "0b5e7f2c-3d41-4a8e-9c6f-1f2e3d4c5b6a";

/// What the workspace answers a call over the daemon's action wire in any other workspace
/// (`app --workspace <id> …`) here: the refusal an agent's call gets on a device the workspace
/// does not let it change apps from.
pub(crate) const AGENT_REFUSAL: &str =
    "the agent runs only on a member's own device, not on one the workspace caps";

/// The line answering the action-wire frame `line`: a workspace action of [`OWN_WORKSPACE`] as
/// the daemon makes it, anything else refused as [`AGENT_REFUSAL`]; `None` for a line that asks
/// nothing.
fn wire_answer(state: &Arc<State>, line: &[u8]) -> Option<String> {
    use tilo_actions::remote::{
        ActionCallError, InvocationReceipt, InvokeArgument, ReceiptStatus, RemoteActionMessage,
        WORKSPACE_GOVERNANCE_PROVIDER, workspace_governance_child,
    };
    let frame = tilo_actions::remote::RemoteActionFrame::decode(line).ok()?;
    if let RemoteActionMessage::CatalogueRequest { correlation, .. } = &frame.message {
        use tilo_actions::remote::{CataloguePage, CatalogueProvider};
        state.calls.lock().expect("calls").push("catalogue".into());
        return Some(tilo_action_line::frame_line(
            RemoteActionMessage::CatalogueResponse {
                correlation: *correlation,
                result: Ok(CataloguePage {
                    providers: vec![CatalogueProvider {
                        provider: WORKSPACE_GOVERNANCE_PROVIDER.into(),
                        workspace: OWN_WORKSPACE.into(),
                        ..CatalogueProvider::default()
                    }],
                    ..CataloguePage::default()
                }),
            },
        ));
    }
    if let RemoteActionMessage::Invoke(request) = &frame.message
        && request.target.provider == WORKSPACE_GOVERNANCE_PROVIDER
        && let Some(child) = request
            .target
            .address
            .resource
            .strip_prefix(&workspace_governance_child(OWN_WORKSPACE, None))
            .and_then(|rest| rest.strip_prefix('/'))
    {
        let args = match &request.argument {
            InvokeArgument::Json(args) => Value::Object(args.clone()),
            _ => Value::Null,
        };
        let path = format!("workspace/{child}#{}", request.target.address.action);
        state.calls.lock().expect("calls").push(path.clone());
        let status = match do_action(state, &path, &args) {
            Ok(value) => ReceiptStatus::Completed {
                output: tilo_actions::ActionOutput {
                    value: Some(value),
                    ..tilo_actions::ActionOutput::default()
                },
            },
            Err(message) => ReceiptStatus::Rejected {
                error: ActionCallError::refused(message),
            },
        };
        return Some(tilo_action_line::frame_line(RemoteActionMessage::Receipt(
            InvocationReceipt {
                invocation: request.invocation,
                status,
            },
        )));
    }
    if let RemoteActionMessage::Invoke(request) = &frame.message {
        state.calls.lock().expect("calls").push(format!(
            "{}#{}",
            request.target.address.resource, request.target.address.action
        ));
    }
    let refused =
        tilo_actions::remote::refuse(&frame.message, ActionCallError::refused(AGENT_REFUSAL))?;
    Some(tilo_action_line::frame_line(refused))
}

/// What `request` asks, as the daemon answers it.
fn answer(state: &Arc<State>, request: &Value) -> Result<Value, String> {
    let params = request.get("params").unwrap_or(&Value::Null);
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let arguments = params.get("arguments").unwrap_or(&Value::Null);
    if name != "tilo_do" {
        state.calls.lock().expect("calls").push(name.to_owned());
    }
    match name {
        "tilo_put_begin" => Ok(json!({"upload": state.next_put.fetch_add(1, Ordering::Relaxed)})),
        "tilo_put_append" => {
            let upload = arguments
                .get("upload")
                .and_then(Value::as_u64)
                .ok_or("no upload")?;
            let offset = arguments
                .get("offset")
                .and_then(Value::as_u64)
                .ok_or("no offset")?;
            let chunk = arguments
                .get("chunk")
                .and_then(Value::as_str)
                .ok_or("no chunk")?;
            let bytes = base64_decode(chunk)?;
            append(
                &mut state.puts.lock().expect("puts"),
                upload,
                offset,
                &bytes,
            )?;
            Ok(json!({}))
        }
        "tilo_put_finish" => {
            let upload = arguments
                .get("upload")
                .and_then(Value::as_u64)
                .ok_or("no upload")?;
            let bytes = state
                .puts
                .lock()
                .expect("puts")
                .remove(&upload)
                .unwrap_or_default();
            let hash = blake3::hash(&bytes).to_hex().to_string();
            write_content(state, &hash, &bytes)?;
            Ok(json!(format!("tilo.content:{hash}")))
        }
        "tilo_do" => {
            let path = arguments
                .get("path")
                .and_then(Value::as_str)
                .ok_or("no path")?;
            let args = arguments.get("args").unwrap_or(&Value::Null);
            do_action(state, path, args)
        }
        other => Err(format!("the daemon offers no {other}")),
    }
}

/// `tilo_do` of `path` with `args`.
fn do_action(state: &Arc<State>, path: &str, args: &Value) -> Result<Value, String> {
    state.calls.lock().expect("calls").push(path.to_owned());
    if let Some(record) = path.strip_suffix("#resolve") {
        let answered = state
            .pending_ask
            .lock()
            .expect("pending ask")
            .take_if(|pending| pending == record)
            .is_some();
        return if answered {
            Ok(json!({}))
        } else {
            Err(format!("nothing asks {record}"))
        };
    }
    if path == "workspace/apps#upload" {
        let file = args.get("file").and_then(Value::as_str).ok_or("no file")?;
        let offset = args
            .get("offset")
            .and_then(Value::as_u64)
            .ok_or("no offset")?;
        let data = args.get("data").and_then(Value::as_str).ok_or("no data")?;
        let bytes = hex::decode(data).map_err(|error| error.to_string())?;
        append(
            &mut state.uploads.lock().expect("uploads"),
            file.to_owned(),
            offset,
            &bytes,
        )?;
        Ok(json!({}))
    } else if path == "workspace/apps#install" {
        install(state, args)
    } else if let Some(verb) = path.strip_prefix("workspace/registries#") {
        registries(verb, args)
    } else if let Some(action) = path.strip_prefix("workspace/apps#") {
        let app = args.get("app").and_then(Value::as_str).ok_or("no app")?;
        match action {
            "uninstall" => {
                let answer = apply(
                    state,
                    Change::Uninstall {
                        app: app.to_owned(),
                        saved_data: SavedData::Delete,
                        dry_run: false,
                    },
                )?;
                state.history.lock().expect("history").remove(app);
                Ok(answer)
            }
            "pin" | "unpin" => apply(
                state,
                Change::SetPinned {
                    app: app.to_owned(),
                    pinned: action == "pin",
                },
            ),
            "earlier" => Ok(json!({ "releases": earlier(state, app) })),
            other => Err(format!("the daemon offers no {other} of an app")),
        }
    } else {
        Err(format!("the daemon offers no {path}"))
    }
}

/// The workspace's install or update of the version `args` names: the bytes a caller put first,
/// else the package the configured registries offer for the root and publisher the workspace
/// recorded, after the runtimes it runs on.
fn install(state: &Arc<State>, args: &Value) -> Result<Value, String> {
    state.asked.lock().expect("asked").push(args.clone());
    let text = |name: &str| {
        args.get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("the install names no {name}"))
    };
    let app = text("app")?;
    let version = text("version")?;
    let package = text("package")?;
    let publisher = text("publisher")?;
    let surface = text("surface")?;
    let dev = args.get("dev").and_then(Value::as_bool).unwrap_or(false);
    let (bytes, payload_from) = if let Some(file) = args.get("file").and_then(Value::as_str) {
        (
            state
                .uploads
                .lock()
                .expect("uploads")
                .get(file)
                .cloned()
                .ok_or_else(|| format!("{file} is no file this device holds"))?,
            None,
        )
    } else {
        let (bytes, registry) =
            fetch_offered(&app, &package, &publisher, &surface, &state.content)?;
        (bytes, Some(registry))
    };
    keep_runtimes(state, &bytes)?;
    let answer = install_package(
        state,
        &bytes,
        &package,
        &publisher,
        &surface,
        dev,
        payload_from,
    )?;
    state
        .history
        .lock()
        .expect("history")
        .entry(app)
        .or_default()
        .push(json!({
            "version": version,
            "surface": surface,
            "package": package,
            "publisher": publisher,
        }));
    Ok(answer)
}

/// The bytes the enabled registries offer for the root and publisher the workspace recorded: the
/// package of that exact version, downloaded and checked against its signed entry.
fn fetch_offered(
    app: &str,
    package: &str,
    publisher: &str,
    surface: &str,
    content: &Path,
) -> Result<(Vec<u8>, String), String> {
    let registries = app_cli::config::load_registries()?;
    for registry in registries.enabled() {
        let Ok(offers) = app_cli::version_offers(app, &registry.name) else {
            continue;
        };
        let Some(offer) = offers.into_iter().find(|offer| {
            offer.tapp_root_hash_hex.eq_ignore_ascii_case(package)
                && offer.publisher_pubkey_hex.eq_ignore_ascii_case(publisher)
        }) else {
            continue;
        };
        if !offer.tapp_surface_hex.eq_ignore_ascii_case(surface) {
            return Err(format!(
                "{} offers version {} of {app} with another surface than the workspace records",
                registry.name, offer.version
            ));
        }
        let staged = tempfile::NamedTempFile::new_in(content).map_err(|error| error.to_string())?;
        app_cli::install::fetch_verified(&offer, staged.path(), &mut |_| {})
            .map_err(|error| error.user_message())?;
        let bytes = std::fs::read(staged.path()).map_err(|error| error.to_string())?;
        return Ok((bytes, registry.base_url.clone()));
    }
    Err(format!(
        "no repository offers the version of {app} the workspace records"
    ))
}

/// Install the runtimes the app of `bytes` runs on and requires, each that this device lacks,
/// from the enabled registries: what the follower does before an app lands without them.
fn keep_runtimes(state: &Arc<State>, bytes: &[u8]) -> Result<(), String> {
    let tapp = tilo_app_package::tapp::read(
        std::io::Cursor::new(bytes),
        &mut tilo_app_package::blobs::DiscardBlobs,
    )
    .map_err(|error| error.to_string())?;
    let manifest = &tapp.meta.manifest;
    let mut wanted: Vec<String> = manifest
        .target
        .as_ref()
        .map(|target| target.runtime.clone())
        .filter(|runtime| !runtime.is_empty())
        .into_iter()
        .collect();
    wanted.extend(
        tilo_app_package::desktop::required_runtime_dependencies(manifest)
            .iter()
            .cloned(),
    );
    for runtime in wanted {
        if app_cli::runtime_installed(&runtime) {
            continue;
        }
        let offer = app_cli::runtime_offer_from_enabled(&runtime)?
            .ok_or_else(|| format!("no repository offers the runtime {runtime}"))?;
        let staged =
            tempfile::NamedTempFile::new_in(&state.content).map_err(|error| error.to_string())?;
        app_cli::install::fetch_verified(&offer, staged.path(), &mut |_| {})
            .map_err(|error| error.user_message())?;
        let bytes = std::fs::read(staged.path()).map_err(|error| error.to_string())?;
        let payload_from = app_cli::config::load_registries()?
            .enabled()
            .find(|registry| registry.name == offer.registry)
            .map(|registry| registry.base_url.clone());
        install_package(
            state,
            &bytes,
            &offer.tapp_root_hash_hex,
            &offer.publisher_pubkey_hex,
            &offer.tapp_surface_hex,
            false,
            payload_from,
        )?;
    }
    Ok(())
}

/// Install `bytes` against the package root, publisher and surface the workspace recorded.
fn install_package(
    state: &Arc<State>,
    bytes: &[u8],
    package: &str,
    publisher: &str,
    surface: &str,
    dev: bool,
    payload_from: Option<String>,
) -> Result<Value, String> {
    let found =
        app_registry::publisher::entry::surface_hex(bytes).map_err(|error| format!("{error:#}"))?;
    if !surface.is_empty() && !found.eq_ignore_ascii_case(surface) {
        return Err("a package installs that is not the surface the workspace records".to_owned());
    }
    let hash = blake3::hash(bytes).to_hex().to_string();
    write_content(state, &hash, bytes)?;
    let (attestors, revoked) = trust();
    apply(
        state,
        Change::Install {
            file: Uploaded {
                source: format!("tilo.content:{hash}"),
            },
            trust: Trust {
                require_package_root: Some(package.to_owned()),
                require_publisher: Some(publisher.to_owned()),
                require_attestor: None,
                allow_self_signed: dev,
                attestors,
                revoked,
            },
            pinned: false,
            replacement: Replacement::Replace,
            ignore_missing_runtime: false,
            dry_run: false,
            payload_from,
        },
    )
}

/// The releases `app` ran before the one it runs now, the most recent first: what going back a
/// version goes back to.
fn earlier(state: &Arc<State>, app: &str) -> Vec<Value> {
    let ran = state
        .history
        .lock()
        .expect("history")
        .get(app)
        .cloned()
        .unwrap_or_default();
    let current = ran.last().cloned();
    let mut out: Vec<Value> = Vec::new();
    for release in ran.iter().rev() {
        if Some(release) == current.as_ref() {
            continue;
        }
        if !out.contains(release) {
            out.push(release.clone());
        }
    }
    out
}

/// The workspace's registries, as this test's record keeps them: `TILO_STORE_CONFIG_DIR`'s
/// `registries.toml`, which a test's reading takes in place of the workspace's record. The rules
/// are `tilo_peer_state::state::package_registries`'s, so the CLI and its tests see the same
/// refusals the workspace gives.
fn registries(verb: &str, args: &Value) -> Result<Value, String> {
    let dir = app_cli::config::config_dir().ok_or_else(|| ConfigError::NoConfigDir.to_string())?;
    let path = dir.join("registries.toml");
    let record = record(&path);
    match verb {
        "list" => Ok(rows(&seeded(&path, record)?)),
        "add" => {
            let mut list = editable(&path, record)?;
            let name = text(args, "name")?;
            let url = text(args, "url")?.trim_end_matches('/').to_owned();
            let owner = text(args, "owner_key")?.to_ascii_lowercase();
            let channel = channel(args.get("channel").and_then(Value::as_str))?;
            if name.trim() != name
                || name.is_empty()
                || name.len() > 128
                || name.chars().any(char::is_control)
            {
                return Err(ConfigError::EmptyName.to_string());
            }
            if list.registries.iter().any(|kept| kept.name == name) {
                return Err(ConfigError::DuplicateName(name).to_string());
            }
            if !valid_url(&url) {
                return Err(ConfigError::InvalidUrl.to_string());
            }
            if !valid_owner(&owner) {
                return Err(ConfigError::InvalidOwnerKey.to_string());
            }
            list.registries.push(RegistryConfig {
                name,
                base_url: url,
                owner_pubkey_hex: owner,
                enabled: true,
                channel,
            });
            save(&path, &list)?;
            Ok(rows(&list))
        }
        "remove" => {
            let mut list = editable(&path, record)?;
            let name = text(args, "name")?;
            let Some(at) = list.registries.iter().position(|kept| kept.name == name) else {
                return Err(ConfigError::NotFound(name).to_string());
            };
            if list.registries.len() == 1 {
                return Err(ConfigError::LastRegistry(name).to_string());
            }
            list.registries.remove(at);
            save(&path, &list)?;
            Ok(rows(&list))
        }
        "enable" | "disable" => {
            let mut list = editable(&path, record)?;
            let name = text(args, "name")?;
            let Some(row) = list.registries.iter_mut().find(|kept| kept.name == name) else {
                return Err(ConfigError::NotFound(name).to_string());
            };
            row.enabled = verb == "enable";
            save(&path, &list)?;
            Ok(rows(&list))
        }
        "channel" => {
            let mut list = editable(&path, record)?;
            let name = text(args, "name")?;
            let channel = channel(args.get("channel").and_then(Value::as_str))?;
            let Some(row) = list.registries.iter_mut().find(|kept| kept.name == name) else {
                return Err(ConfigError::NotFound(name).to_string());
            };
            row.channel = channel;
            save(&path, &list)?;
            Ok(rows(&list))
        }
        other => Err(format!("the daemon offers no registry {other}")),
    }
}

/// The registry record at `path` as it stands: absent, unreadable, or its list.
enum Record {
    Missing,
    Broken(String),
    Kept(RegistriesFile),
}

fn record(path: &Path) -> Record {
    match std::fs::read_to_string(path) {
        Ok(text) => match toml::from_str::<RegistriesFile>(&text) {
            Ok(list) => Record::Kept(list),
            Err(error) => Record::Broken(error.to_string()),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Record::Missing,
        Err(error) => Record::Broken(error.to_string()),
    }
}

/// The list a read answers: a fresh record seeds the official registry, a record whose pin was
/// emptied is repaired, and one this test cannot read is answered with the seed in memory and
/// never overwritten.
fn seeded(path: &Path, record: Record) -> Result<RegistriesFile, String> {
    match record {
        Record::Missing => {
            let list = RegistriesFile::seeded();
            if !list.registries.is_empty() {
                save(path, &list)?;
            }
            Ok(list)
        }
        Record::Broken(_) => Ok(RegistriesFile::seeded()),
        Record::Kept(mut list) => {
            // The row stays the record's; only the reading is whole, as the workspace's.
            if let Some(official) = app_cli::config::official_owner_pubkey() {
                for row in &mut list.registries {
                    if row.name == "Tilo main"
                        && (row.owner_pubkey_hex.is_empty()
                            || !row.owner_pubkey_hex.bytes().any(|byte| byte != b'0'))
                    {
                        row.owner_pubkey_hex.clone_from(&official);
                    }
                }
            }
            Ok(list)
        }
    }
}

/// The list an edit changes: a record this test cannot read is refused, never overwritten.
fn editable(path: &Path, record: Record) -> Result<RegistriesFile, String> {
    match record {
        Record::Broken(error) => Err(format!(
            "the existing registry configuration is invalid; fix it before saving: {error}"
        )),
        other => seeded(path, other),
    }
}

fn save(path: &Path, list: &RegistriesFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text =
        toml::to_string_pretty(list).map_err(|error| ConfigError::Encode(error).to_string())?;
    std::fs::write(path, text).map_err(|error| ConfigError::Write(error).to_string())
}

/// The registries as the workspace's `registry.list` answers them.
fn rows(list: &RegistriesFile) -> Value {
    let rows: Vec<Value> = list
        .registries
        .iter()
        .map(|row| {
            json!({
                "name": row.name,
                "base_url": row.base_url,
                "owner_pubkey_hex": row.owner_pubkey_hex,
                "enabled": row.enabled,
                "channel": match row.channel {
                    ReleaseChannel::Stable => "stable",
                    ReleaseChannel::Development => "development",
                },
            })
        })
        .collect();
    json!({ "registries": rows })
}

fn text(args: &Value, name: &str) -> Result<String, String> {
    args.get(name)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("a registry change names no {name}"))
}

fn channel(name: Option<&str>) -> Result<ReleaseChannel, String> {
    match name {
        None | Some("stable") => Ok(ReleaseChannel::Stable),
        Some("development") => Ok(ReleaseChannel::Development),
        Some(other) => Err(format!(
            "a registry offers `stable` or `development` releases, not {other}"
        )),
    }
}

/// Whether `base` is a credential-free HTTPS address, or loopback HTTP for development, with no
/// query or fragment (`tilo_peer_state::state::package_registries::valid_base_url`).
fn valid_url(base: &str) -> bool {
    if base.trim() != base || base.len() > 2048 || base.chars().any(char::is_control) {
        return false;
    }
    if base.contains('@') || base.contains('?') || base.contains('#') {
        return false;
    }
    let (rest, loopback_allowed) = if let Some(rest) = base.strip_prefix("https://") {
        (rest, false)
    } else if let Some(rest) = base.strip_prefix("http://") {
        (rest, true)
    } else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return false;
    }
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    if host.is_empty() {
        return false;
    }
    !loopback_allowed || loopback(host)
}

fn loopback(host: &str) -> bool {
    host == "::1"
        || host == "localhost"
        || host.ends_with(".localhost")
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|address| address.is_loopback())
}

/// A pinned owner key: 64 hexadecimal characters, never the placeholder.
fn valid_owner(key: &str) -> bool {
    key.len() == 64
        && !key.eq_ignore_ascii_case("0".repeat(64).as_str())
        && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Make `change` to this device's store, answering what it said.
fn apply(state: &Arc<State>, change: Change) -> Result<Value, String> {
    // The device's daemon keeps its stores, as production's does at its start.
    package_store::system_settings::keep_the_device_stores();
    let store = package_store::PackageStore::at(&state.store);
    let catalog = package_store::Catalog::at(&state.store, package_store::SystemStore::from_env());
    let content = state.content.clone();
    let files = move |source: &str| {
        source
            .strip_prefix("tilo.content:")
            .map(|hash| content.join(hash))
            .filter(|path| path.is_file())
    };
    let report = package_actions::apply(
        &Target {
            store: &store,
            catalog: &catalog,
            max_store_bytes: package_store::DEFAULT_MAX_STORE_BYTES,
            device: None,
        },
        change,
        &Entry::Device(&files),
    )?;
    Ok(json!({"lines": report.lines, "warnings": report.warnings}))
}

/// The workspace's package trust, as the test states it in `TILO_WORKSPACE_TRUST` (the same
/// reading the installer and a program of the person's take).
fn trust() -> (Vec<TrustedAttestor>, Vec<RevokedKey>) {
    let Ok(text) = std::env::var("TILO_WORKSPACE_TRUST") else {
        return (Vec::new(), Vec::new());
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return (Vec::new(), Vec::new());
    };
    let rows = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let attestors = rows("attestors")
        .into_iter()
        .filter_map(|row| {
            Some(TrustedAttestor {
                id: row.get("id")?.as_str()?.to_owned(),
                pubkey_hex: row.get("pubkey_hex")?.as_str()?.to_owned(),
                scope: AttestorScope::parse(
                    row.get("scope").and_then(Value::as_str).unwrap_or("all"),
                )
                .ok()?,
            })
        })
        .collect();
    let revoked = rows("revoked")
        .into_iter()
        .filter_map(|row| {
            Some(RevokedKey {
                pubkey_hex: row.get("pubkey_hex")?.as_str()?.to_owned(),
                reason: row
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    (attestors, revoked)
}

/// Keep `bytes` as the content `hash`.
fn write_content(state: &Arc<State>, hash: &str, bytes: &[u8]) -> Result<(), String> {
    std::fs::create_dir_all(&state.content).map_err(|error| error.to_string())?;
    std::fs::write(state.content.join(hash), bytes).map_err(|error| error.to_string())
}

/// Append `bytes` at `offset` to `parts[name]`.
fn append<K: Ord>(
    parts: &mut BTreeMap<K, Vec<u8>>,
    name: K,
    offset: u64,
    bytes: &[u8],
) -> Result<(), String> {
    let at = usize::try_from(offset).map_err(|error| error.to_string())?;
    let held = parts.entry(name).or_default();
    // The same content may be put again: a piece at zero starts it over, which is the same
    // bytes for the same hash. Any other piece must follow where the file so far ends.
    if at == 0 {
        held.clear();
    } else if at != held.len() {
        return Err(format!(
            "a piece starts at {at}, not where {} ends",
            held.len()
        ));
    }
    held.extend_from_slice(bytes);
    Ok(())
}

/// Standard base64, as a put's chunk is written.
fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|error| error.to_string())
}
