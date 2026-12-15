//! What an MCP client says as it opens a server, and the server side that reads it: a confined
//! environment's server, which its `ush` asks for. Every other client reaches the device's
//! daemon, which serves a desktop session's windows and seat as providers of its one dispatch.

use std::ffi::OsString;
use std::io::{self, BufRead as _};
use std::path::PathBuf;
use tilo_socket::Stream;

/// What the agent's harness calls this session ([`SESSION_NAME`]), when it calls it anything: the
/// name a person or harness set for it in `T_SESSION_NAME`, as a session is named. `None` when
/// none is set: the agent is then shown by its product's name.
#[must_use]
pub fn session_name() -> Option<String> {
    session_name_in(&|name| std::env::var(name).ok())
}

/// [`session_name`], from the environment `var` reads.
fn session_name_in(var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let name = var("T_SESSION_NAME")
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())?;
    Some(name.chars().take(MAX_SESSION_NAME).collect())
}

/// The variable naming the file that holds the agent key this client presents: the key a person
/// started their session with for an agent (`tilo-session --agent-key FILE`), which the session's
/// daemon admits without asking them, as the agent the key's grant names.
pub const AGENT_KEY_ENV: &str = "TILO_AGENT_KEY";

/// The agent key in the file [`AGENT_KEY_ENV`] names, when it names one.
///
/// # Errors
/// The variable names a file that cannot be read, or holds no key.
pub fn agent_key() -> io::Result<Option<String>> {
    let Some(path) = std::env::var_os(AGENT_KEY_ENV).filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    let path = PathBuf::from(path);
    let text = std::fs::read_to_string(&path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "{AGENT_KEY_ENV} names {}, which could not be read: {error}",
                path.display()
            ),
        )
    })?;
    key_text(&text).map(Some).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{AGENT_KEY_ENV} names {}, which holds no agent key",
                path.display()
            ),
        )
    })
}

/// What an agent key the session makes begins with, so it is recognised wherever it leaks.
pub const AGENT_KEY_PREFIX: &str = "tilo_ak_";

/// The secret of the grant key the agent key `key` stands for (an ed25519 seed): whoever holds
/// the key holds the grant its person's root certified for it, and nothing else derives it.
#[must_use]
pub fn agent_key_seed(key: &str) -> [u8; 32] {
    blake3::derive_key("tilo agent key grant v1", key.trim().as_bytes())
}

/// The most characters an agent key is.
const MAX_KEY: usize = 128;

/// `text` as an agent key: one word of printable ASCII, at most [`MAX_KEY`] long.
#[must_use]
pub fn key_text(text: &str) -> Option<String> {
    let key = text.trim();
    (!key.is_empty() && key.len() <= MAX_KEY && key.bytes().all(|byte| byte.is_ascii_graphic()))
        .then(|| key.to_owned())
}

/// The server of the confined environment this process runs in, when its
/// environment names one ([`tilo_paths::login::AGENT_SOCKET_ENV`]): an absolute
/// path, as `ush` sets it.
#[must_use]
pub fn environment_server(named: Option<OsString>) -> Option<PathBuf> {
    named.map(PathBuf::from).filter(|path| path.is_absolute())
}

/// The most the server reads from a client before it is admitted: its
/// `initialize` and any discovery probe before it.
#[cfg(not(target_arch = "wasm32"))]
const MAX_HELLO: usize = 64 * 1024;
/// What a client that gave no name of its own is called: what the person who decides who it is
/// reads, and what the workspace calls it until it says otherwise.
pub const UNNAMED_CLIENT: &str = "MCP client";
/// The most of a client's own name the person is shown.
const MAX_CLIENT_NAME: usize = 64;
/// The most of a session's own name the person is shown.
const MAX_SESSION_NAME: usize = 64;

/// What a connecting client said about itself in its `initialize`. It is
/// shown to the person who decides; it is never authority: the client
/// chooses neither the actor it acts as nor the workspace it acts in.
#[derive(Clone, Debug, PartialEq)]
pub struct Hello {
    /// The whole `initialize` request, answered once the person admits it.
    pub request: serde_json::Value,
    /// `clientInfo.name`, trimmed, bounded and stripped of control
    /// characters; `MCP client` when it gave none.
    pub client_name: String,
    /// `clientInfo.version`, as bounded.
    pub client_version: Option<String>,
    /// The workspace the client asks to work in ([`WORKSPACE`]), by id: a request the person
    /// decides, admitted only for a workspace they may let an agent into. `None` asks for the
    /// workspace in front of them.
    pub workspace: Option<String>,
    /// The language the client reads ([`LANGUAGE`]), as it declares it: its listings name
    /// their actions in it.
    pub language: Option<String>,
    /// The agent key the client presents ([`KEY`]): the one the person started the session with
    /// for an agent, which admits it as that key's agent without asking them; one the session does
    /// not hold, or one taken back, is refused. Kept out of [`Self::request`].
    pub key: Option<String>,
    /// What the client calls its session ([`SESSION_NAME`]), as its own harness names it ("Office
    /// Hours"): what the person's shell shows the agent by, instead of the product's name. Never
    /// authority: it names nothing the client may act as.
    pub session_name: Option<String>,
}

/// Where a client's `initialize` names the workspace it asks to work in, by id:
/// `params.capabilities.experimental["so.tilo"].workspace`. `--connect --workspace ID` writes it.
pub const WORKSPACE: &str = "/params/capabilities/experimental/so.tilo/workspace";

/// Where a client's `initialize` presents an agent key: `params.capabilities.experimental
/// ["so.tilo"].key`. `--connect` and `tilo mcp` write the key [`AGENT_KEY_ENV`] names.
pub const KEY: &str = "/params/capabilities/experimental/so.tilo/key";

/// Where a client's `initialize` names the session it is: `params.capabilities.experimental
/// ["so.tilo"]["session-name"]`, as its own harness names it. `tilo mcp` writes it.
pub const SESSION_NAME: &str = "/params/capabilities/experimental/so.tilo/session-name";

/// Where a client's `initialize` says which language it reads (`de-DE`): `params.capabilities
/// .experimental["so.tilo"]["language"]`. MCP names no locale field, so it is one of ours; a
/// client that gives none reads the person's own.
pub const LANGUAGE: &str = "/params/capabilities/experimental/so.tilo/language";

/// Why the server would not ask the person at all.
#[derive(Debug)]
pub enum HelloError {
    /// The client sent something before, or instead of, `initialize`: it is
    /// answered with this JSON-RPC id, then the connection closes.
    NotInitialize(serde_json::Value),
    /// The client supplied a credential that cannot name a grant. Dropping it
    /// would let the same request use the login's ambient authority instead.
    InvalidKey(serde_json::Value),
    /// The client asked whether the server speaks a newer protocol before
    /// it initializes (MCP's `server/discover`). The server does not, so this
    /// request with this id is answered "method not found", and the client
    /// goes on to `initialize` on the same connection, as the protocol has
    /// it fall back. Nothing is asked of the person and nothing runs.
    Discover(serde_json::Value),
    /// The line was unreadable, over `MAX_HELLO`, or the client left.
    Io(io::Error),
}

fn bounded_text(value: Option<&serde_json::Value>) -> Option<String> {
    tilo_actions::context::one_line(value?.as_str()?, MAX_CLIENT_NAME)
}

/// The client's own name as the `params` of its `initialize` give it: `clientInfo.name`,
/// trimmed, bounded and stripped of control characters. `None` when it gives none.
#[must_use]
pub fn client_name(params: &serde_json::Value) -> Option<String> {
    bounded_text(params.pointer("/clientInfo/name"))
}

/// The request a client may send before `initialize` to learn whether the
/// server speaks a newer protocol revision.
const DISCOVER: &str = "server/discover";

/// Parse a line a connection sends before it is admitted. Only an
/// `initialize` request opens the server; a `server/discover` probe is
/// answered as unsupported; anything else — a tool call, a notification,
/// junk — is refused before the person is asked, and nothing it asked for
/// runs.
///
/// # Errors
/// Returns [`HelloError::Discover`] for a discovery probe and
/// [`HelloError::NotInitialize`] for anything else but `initialize`.
/// A malformed explicit credential returns [`HelloError::InvalidKey`].
pub fn parse_hello(line: &[u8]) -> Result<Hello, HelloError> {
    let request: serde_json::Value = serde_json::from_slice(line)
        .map_err(|_| HelloError::NotInitialize(serde_json::Value::Null))?;
    let id = request
        .get("id")
        .filter(|id| id.is_string() || id.is_i64() || id.is_u64())
        .cloned();
    let Some(id) = id else {
        return Err(HelloError::NotInitialize(serde_json::Value::Null));
    };
    if request.get("jsonrpc").and_then(serde_json::Value::as_str) != Some("2.0") {
        return Err(HelloError::NotInitialize(id));
    }
    match request.get("method").and_then(serde_json::Value::as_str) {
        Some("initialize") => {}
        Some(DISCOVER) => return Err(HelloError::Discover(id)),
        _ => return Err(HelloError::NotInitialize(id)),
    }
    // The key is the client's secret: it is read here and kept nowhere the request goes.
    let mut request = request;
    let key = request
        .pointer_mut("/params/capabilities/experimental/so.tilo")
        .and_then(serde_json::Value::as_object_mut)
        .and_then(|ours| ours.remove("key"))
        .map(|key| {
            key.as_str()
                .and_then(key_text)
                .ok_or(HelloError::InvalidKey(id))
        })
        .transpose()?;
    let info = request.pointer("/params/clientInfo");
    Ok(Hello {
        key,
        client_name: bounded_text(info.and_then(|info| info.get("name")))
            .unwrap_or_else(|| UNNAMED_CLIENT.to_owned()),
        client_version: bounded_text(info.and_then(|info| info.get("version"))),
        session_name: bounded_text(request.pointer(SESSION_NAME)),
        language: bounded_text(request.pointer(LANGUAGE)),
        workspace: bounded_text(request.pointer(WORKSPACE)),
        request,
    })
}

/// Read exactly one line from `reader`, a byte at a time, so nothing the
/// client sent after it is consumed before the connection is admitted.
/// `budget` is what is left of [`MAX_HELLO`] for everything the client sends
/// before its `initialize`, so probes cannot keep an unadmitted connection
/// reading without end.
#[cfg(not(target_arch = "wasm32"))]
fn read_hello_line(reader: &mut impl io::Read, budget: &mut usize) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    let mut byte = [0_u8; 1];
    loop {
        match reader.read(&mut byte) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the client left before it said who it is",
                ));
            }
            Ok(_) => {
                let [byte] = byte;
                if byte == b'\n' {
                    return Ok(line);
                }
                let Some(left) = budget.checked_sub(1) else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "the initialize request is too long",
                    ));
                };
                *budget = left;
                line.push(byte);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// The JSON-RPC "method not found" answer to a `server/discover` probe.
#[cfg(not(target_arch = "wasm32"))]
fn not_found_reply(id: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": -32601, "message": format!("Method not found: {DISCOVER}")}
    })
}

/// A JSON-RPC error reply the server sends before it closes.
#[must_use]
pub fn error_reply(id: &serde_json::Value, message: &str) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":id,"error":{"code":-32001,"message":message}})
}

#[cfg(not(target_arch = "wasm32"))]
fn write_line(stream: &mut Stream, value: &serde_json::Value) {
    use std::io::Write;
    let _ = stream.write_all(format!("{value}\n").as_bytes());
    let _ = stream.flush();
}

/// Whether the client on `stream` is still connected: a waiting prompt for
/// a client that left is withdrawn rather than answered for nobody.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn client_connected(stream: &Stream) -> bool {
    tilo_socket::connected(stream)
}

/// Serve one MCP server connection, whose peer the session has already
/// checked: read its `initialize`, `ask` the person (with a probe that says
/// whether the client is still there), and only once they admit it answer
/// that `initialize` and every later request as the admitted agent, over the
/// provider's ordinary check. Before then the server reads nothing more, so no
/// request a client queued behind its `initialize` can run unadmitted. A
/// refusal answers the `initialize` with a JSON-RPC error and closes.
///
/// # Errors
/// Returns transport errors; a refusal is `Ok`.
/// Close after a refusal without a reset: a client that already queued more
/// lines would otherwise have the error discarded with its unread input.
/// Half-close, then drain a bounded amount briefly.
#[cfg(not(target_arch = "wasm32"))]
fn finish_refusal(stream: &mut Stream) {
    use std::io::Read as _;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(200)));
    let mut sink = [0u8; 4096];
    let mut drained = 0usize;
    while drained < 64 * 1024 {
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained = drained.saturating_add(n),
        }
    }
}

/// The first line a client sends the server, read a byte at a time so nothing
/// after it is consumed, within the bound and time an `initialize` gets.
/// What it says decides how the connection is served: [`is_control_request`].
///
/// # Errors
/// The client left, sent too much, or said nothing in time.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_first_line(stream: &mut Stream) -> io::Result<Vec<u8>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(std::time::Duration::from_secs(5)))?;
    let mut budget = MAX_HELLO;
    read_hello_line(stream, &mut budget)
}

/// Whether `line` is a request of the desktop's control protocol — one JSON
/// object naming its `op`, or an action frame naming its `version` — rather
/// than MCP's JSON-RPC. `tilo do` and `tilo open` send frames from inside a
/// terminal app.
#[must_use]
pub fn is_control_request(line: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(line).is_ok_and(|request| {
        (request.get("op").is_some_and(serde_json::Value::is_string)
            || request
                .get("version")
                .is_some_and(serde_json::Value::is_u64))
            && request.get("jsonrpc").is_none()
    })
}

/// Serve one accepted connection as the server `admit` builds once the client said who it is
/// (its `initialize`, `hello`): the host decides who the connection is, asking whom it asks
/// while `connected` says the client is still there, and builds the server it acts through, or
/// refuses it with the reason the client is told: a host that builds its callers itself (a
/// workspace's server, for a program in the workspace's machine) admits it through this.
///
/// # Errors
/// Returns transport errors; a refusal is `Ok`.
#[cfg(not(target_arch = "wasm32"))]
pub fn serve_as<H>(
    mut stream: Stream,
    first: Option<Vec<u8>>,
    admit: impl FnOnce(&Hello, &dyn Fn() -> bool) -> Result<crate::McpServer<H>, String>,
) -> io::Result<()>
where
    H: tilo_actions::remote::ActionProvider + Send + Sync + 'static,
{
    let Some(hello) = opening_hello(&mut stream, first)? else {
        return Ok(());
    };
    let probe = {
        let stream = stream.try_clone()?;
        move || client_connected(&stream)
    };
    match admit(&hello, &probe) {
        Ok(server) => serve_server(
            stream,
            hello.request,
            server.in_language(hello.language.clone()),
        ),
        Err(message) => {
            let id = hello.request.get("id").cloned().unwrap_or_default();
            write_line(&mut stream, &error_reply(&id, &message));
            finish_refusal(&mut stream);
            Ok(())
        }
    }
}

/// The client's `initialize` on `stream`, after `first` when that was read already; `None`
/// when the client sent something else first, which was answered and the connection ended.
#[cfg(not(target_arch = "wasm32"))]
fn opening_hello(stream: &mut Stream, mut first: Option<Vec<u8>>) -> io::Result<Option<Hello>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(std::time::Duration::from_secs(5)))?;
    let mut budget = MAX_HELLO.saturating_sub(first.as_ref().map_or(0, Vec::len));
    let hello = loop {
        let line = match first.take() {
            Some(line) => Ok(line),
            None => read_hello_line(stream, &mut budget),
        };
        match line
            .map_err(HelloError::Io)
            .and_then(|line| parse_hello(&line))
        {
            Ok(hello) => break hello,
            Err(HelloError::Discover(id)) => {
                // A client that does not read its answers is not waited on.
                use std::io::Write as _;
                stream.write_all(format!("{}\n", not_found_reply(&id)).as_bytes())?;
            }
            Err(HelloError::InvalidKey(id)) => {
                write_line(
                    stream,
                    &error_reply(&id, "the supplied agent key is invalid"),
                );
                finish_refusal(stream);
                return Ok(None);
            }
            Err(HelloError::NotInitialize(id)) => {
                write_line(
                    stream,
                    &error_reply(
                        &id,
                        "the MCP server opens with initialize; nothing else is answered before the \
                     person admits this client",
                    ),
                );
                finish_refusal(stream);
                return Ok(None);
            }
            Err(HelloError::Io(error)) => return Err(error),
        }
    };
    stream.set_read_timeout(None)?;
    Ok(Some(hello))
}

/// Answer `initialize`, the client's first request, as `server`, then every request after it,
/// until the client leaves.
#[cfg(not(target_arch = "wasm32"))]
fn serve_server<H>(
    mut stream: Stream,
    initialize: serde_json::Value,
    server: crate::McpServer<H>,
) -> io::Result<()>
where
    H: tilo_actions::remote::ActionProvider + Send + Sync + 'static,
{
    let server = std::sync::Arc::new(server);
    let runtime = tilo_rt::try_app().map_err(io::Error::other)?;
    if let Some(reply) = runtime
        .block_on(server.handle(initialize))
        .map_err(io::Error::other)?
    {
        crate::lines::write_reply(&mut stream, &reply)?;
    }
    let input = crate::lines::spawn_reader(stream.try_clone()?)?;
    let ended = crate::lines::serve_lines(
        runtime,
        input,
        &mut stream,
        |request| crate::lines::mcp_answer(&server, request),
        None,
    );
    let _ = stream.shutdown(std::net::Shutdown::Both);
    ended
}

/// What the relay writes into a client's `initialize`, under
/// `params.capabilities.experimental["so.tilo"]`: the workspace it asks for
/// ([`WORKSPACE`]), the agent key it presents ([`KEY`]) and the session it is
/// ([`SESSION_NAME`]).
#[derive(Clone, Debug, Default)]
pub struct Asking {
    pub workspace: Option<String>,
    pub key: Option<String>,
    pub session_name: Option<String>,
}

impl Asking {
    #[cfg(not(target_arch = "wasm32"))]
    fn is_empty(&self) -> bool {
        self.workspace.is_none() && self.key.is_none() && self.session_name.is_none()
    }

    /// `line` with what this asks written in, when it is the client's `initialize`; `None` for
    /// any other line, which goes to the server as it is.
    #[must_use]
    pub fn written_into(&self, line: &[u8]) -> Option<Vec<u8>> {
        let mut request: serde_json::Value = serde_json::from_slice(line).ok()?;
        if request.get("method").and_then(serde_json::Value::as_str) != Some("initialize") {
            return None;
        }
        let params = request
            .as_object_mut()?
            .entry("params")
            .or_insert_with(|| serde_json::json!({}));
        let mut at = params;
        for key in ["capabilities", "experimental", "so.tilo"] {
            at = at
                .as_object_mut()?
                .entry(key)
                .or_insert_with(|| serde_json::json!({}));
        }
        let ours = at.as_object_mut()?;
        if let Some(workspace) = &self.workspace {
            ours.insert("workspace".into(), serde_json::json!(workspace));
        }
        if let Some(key) = &self.key {
            ours.insert("key".into(), serde_json::json!(key));
        }
        if let Some(name) = &self.session_name {
            ours.insert("session-name".into(), serde_json::json!(name));
        }
        serde_json::to_vec(&request).ok()
    }
}

/// Relay this process's stdin to `stream` and `stream` to its stdout; the
/// client's `initialize` says what `asking` asks, when it asks anything.
#[cfg(not(target_arch = "wasm32"))]
pub fn bridge_stdio(mut stream: Stream, asking: Asking) -> io::Result<()> {
    let mut writer = stream.try_clone()?;
    std::thread::Builder::new()
        .name("tilo-mcp-proxy-stdin".into())
        .spawn(move || {
            let result = if asking.is_empty() {
                relay(&mut io::stdin().lock(), &mut writer)
            } else {
                relay_asking(
                    &mut io::BufReader::new(io::stdin().lock()),
                    &mut writer,
                    &asking,
                )
            };
            let _ = writer.shutdown(std::net::Shutdown::Write);
            result
        })?;
    relay(&mut stream, &mut io::stdout().lock())?;
    Ok(())
}

/// [`relay`], with the client's `initialize` saying what `asking` asks: the
/// lines before it, and it, are read whole; everything after is copied as it
/// comes.
pub fn relay_asking(
    from: &mut impl io::BufRead,
    to: &mut impl io::Write,
    asking: &Asking,
) -> io::Result<u64> {
    /// The most the client sends before its `initialize` is through, as the
    /// server reads it.
    const MOST: u64 = 64 * 1024;
    let mut total = 0_u64;
    loop {
        let mut line = Vec::new();
        let read =
            io::Read::take(&mut *from, MOST.saturating_sub(total)).read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(total);
        }
        total = total.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        let body = line.strip_suffix(b"\n").unwrap_or(&line);
        let asked = asking.written_into(body);
        match &asked {
            Some(rewritten) => {
                to.write_all(rewritten)?;
                to.write_all(b"\n")?;
            }
            None => to.write_all(&line)?,
        }
        to.flush()?;
        if asked.is_some() || total >= MOST {
            break;
        }
    }
    Ok(total.saturating_add(relay(from, to)?))
}

/// Copy `from` to `to`, flushing after every read. A client waits for each
/// reply before it sends the next request, so a reply must not sit in a
/// buffer until more arrives: `io::copy` into a buffered stdout fills its
/// buffer and writes only when it is full or the stream ends.
pub fn relay(from: &mut impl io::Read, to: &mut impl io::Write) -> io::Result<u64> {
    let mut buffer = [0_u8; 16 * 1024];
    let mut total = 0_u64;
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => return Ok(total),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        to.write_all(buffer.get(..read).unwrap_or_default())?;
        to.flush()?;
        total = total.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
    }
}

// What they prove is the Unix server's: it serves on Unix sockets alone.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    #[test]
    fn a_sessions_name_comes_from_its_harness() {
        let named = |vars: &'static [(&'static str, &'static str)]| {
            session_name_in(&move |name| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            })
        };
        assert_eq!(
            named(&[("T_SESSION_NAME", "  Office Hours ")]).as_deref(),
            Some("Office Hours"),
            "the name a harness set wins, trimmed"
        );
        assert_eq!(
            named(&[("T_SESSION_NAME", "  ")]),
            None,
            "a blank name names nothing"
        );
        assert_eq!(named(&[]), None);
    }

    tilo_test_env::scenario! {
        fn a_client_opens_its_server_with_initialize;

        phase a_bad_explicit_key_is_not_a_keyless_admission;
        {
            for key in [serde_json::Value::Null, serde_json::json!(false),
                        serde_json::json!(""), serde_json::json!("two words")] {
                let request = serde_json::json!({
                    "jsonrpc":"2.0", "id":9, "method":"initialize",
                    "params":{"capabilities":{"experimental":{"so.tilo":{"key":key}}}}
                });
                assert!(matches!(parse_hello(request.to_string().as_bytes()),
                    Err(HelloError::InvalidKey(id)) if id == 9));
            }
        }

        phase control_requests_are_told_from_mcp_by_their_op;
        {
            assert!(is_control_request(br#"{"op":"state_dump"}"#));
            assert!(is_control_request(
                br#"{"version":3,"message":{"CatalogueRequest":{"correlation":1}}}"#
            ));
            assert!(!is_control_request(
                br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#
            ));
            assert!(!is_control_request(br#"{"jsonrpc":"2.0","op":"x"}"#));
            assert!(!is_control_request(br#"{"op":7}"#));
            assert!(!is_control_request(b"op"));
        }

        phase a_client_in_an_environment_names_its_environments_server;
        {
            let own = PathBuf::from("/run/tilo/agent.sock");
            assert_eq!(
                environment_server(Some(own.clone().into())),
                Some(own),
                "the environment names its server"
            );
            assert_eq!(
                environment_server(Some("run/tilo/agent.sock".into())),
                None,
                "only an absolute path names one"
            );
            assert_eq!(environment_server(None), None);
        }

        phase a_client_names_the_workspace_it_asks_for;
        {
            let hello = parse_hello(
                br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{"experimental":{"so.tilo":{"workspace":"3f2c"}}},"clientInfo":{"name":"Claude Code"}}}"#,
            )
            .unwrap();
            assert_eq!(hello.workspace.as_deref(), Some("3f2c"));
            let anywhere = parse_hello(
                br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"Claude Code"}}}"#,
            )
            .unwrap();
            assert_eq!(anywhere.workspace, None, "the workspace in front");
        }

        phase only_an_initialize_request_opens_the_server;
        {
            let refused = |line: &str| match parse_hello(line.as_bytes()) {
                Err(HelloError::NotInitialize(id)) => id,
                other => panic!("{line}: {other:?}"),
            };
            assert_eq!(
                refused(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{}}"#),
                serde_json::json!(4)
            );
            assert_eq!(
                refused(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
                serde_json::Value::Null
            );
            assert_eq!(refused("not json"), serde_json::Value::Null);
            assert!(matches!(
                parse_hello(br#"{"jsonrpc":"2.0","id":"probe","method":"server/discover","params":{}}"#),
                Err(HelloError::Discover(id)) if id == "probe"
            ));
            let hello = parse_hello(
                br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"  Claude\u0007 Code ","version":"2.1"}}}"#,
            )
            .unwrap();
            assert_eq!(hello.client_name, "Claude Code");
            assert_eq!(hello.client_version.as_deref(), Some("2.1"));
            let anonymous =
                parse_hello(br#"{"jsonrpc":"2.0","id":"a","method":"initialize","params":{}}"#)
                    .unwrap();
            assert_eq!(anonymous.client_name, "MCP client");
        }
    }
}
