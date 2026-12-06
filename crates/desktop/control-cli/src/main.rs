//! `tilo-control` — drive a running Tilo desktop through its control sockets.
//!
//! Wraps the compositor's JSON control protocol (one request and one response
//! per line, defined by `shell::shell::test_control`) so scripts don't have to
//! glue `socat` to `jq`. Two sockets speak it:
//!
//! - the device admin's control socket,
//!   `$XDG_RUNTIME_DIR/tilo-session/admin-control.sock`, which every build
//!   serves in the device admin's session once first login is complete. It
//!   answers the action model — its frames, `state-dump`, `windows` — and is
//!   where those subcommands go by default;
//! - the development test-control socket, bound only by development builds
//!   at `$TILO_TEST_CONTROL`, which also takes synthetic input and
//!   screenshots. Input subcommands go there (default
//!   `$XDG_RUNTIME_DIR/tilo-session/test-control.sock`), and a set
//!   `$TILO_TEST_CONTROL` routes every subcommand there.
//!
//! `--socket PATH` overrides both. No `clap`, no async, just stdlib +
//! `serde_json`. Run `--help` for the subcommand list.
//!
//! Exit codes: `0` on `Ok`/`Targets`/`State`, `1` on `Err` (echoing
//! `err.code`/`err.message` to stderr), `2` on argv / I/O / parse failures.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use tilo_control::client::{checkout_session, connect, round_trip};
use tilo_control::{TEST_CONTROL_ENV, admin_socket_path, default_socket_path};

/// Which socket a command was routed to, so a failure to reach it can say
/// what that socket is and how to get one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SocketKind {
    Named,
    Admin,
    /// The default development test-control socket.
    TestControl,
}

/// Pick the socket: `--socket`, else `$TILO_TEST_CONTROL`, else the default
/// in the private runtime directory — the admin control socket for the
/// action model, the test-control socket for synthetic input. Never a shared
/// directory: without a runtime directory the caller has to name the socket.
fn resolve_socket(
    flag: Option<PathBuf>,
    env: Option<OsString>,
    runtime_dir: Option<OsString>,
    semantic: bool,
    checkout_session: Option<PathBuf>,
) -> Result<(PathBuf, SocketKind), ParseError> {
    if let Some(path) = flag
        .or_else(|| env.filter(|env| !env.is_empty()).map(PathBuf::from))
        .or(checkout_session)
    {
        return Ok((path, SocketKind::Named));
    }
    let default = if semantic {
        admin_socket_path(runtime_dir).map(|path| (path, SocketKind::Admin))
    } else {
        default_socket_path(runtime_dir).map(|path| (path, SocketKind::TestControl))
    };
    default.ok_or_else(|| {
        ParseError::Usage(format!(
            "no control socket: pass --socket PATH or set ${TEST_CONTROL_ENV} \
             (XDG_RUNTIME_DIR is unset or relative, so there is no default; a login \
             or ssh session as the desktop's own account sets it)"
        ))
    })
}

/// Where `cargo headless` keeps a session it started from a checkout: its state directory under
/// the checkout's target directory, and in it the file the session writes once it answers.
/// What to do when the socket cannot be reached: what it is, why it may be
/// missing, and the route that works.
fn connect_hint(kind: SocketKind, error: &std::io::Error) -> String {
    match (kind, error.kind()) {
        (SocketKind::Admin, std::io::ErrorKind::PermissionDenied) => {
            "the admin control socket belongs to another account; it serves only the account \
             whose session it is"
                .to_string()
        }
        (SocketKind::Admin, _) => "the desktop serves the admin control socket in the device \
             admin's session once first login is complete. Run this as the account that set \
             the device up (its own login or ssh), with the desktop signed in. A development \
             session is reached with TILO_TEST_CONTROL=<socket> instead."
            .to_string(),
        (SocketKind::TestControl, _) => format!(
            "synthetic input and screenshots exist only in a development session started with \
             ${TEST_CONTROL_ENV} (a dev-overrides build). To drive a desktop, use the action \
             model instead: `tilo action list`, `tilo do`, `windows`."
        ),
        (SocketKind::Named, _) => {
            "is the desktop running, and is this the socket it bound?".to_string()
        }
    }
}

/// What a person reads when the admin's socket turns their process away:
/// the desktop's own words for why (another account, a sandboxed app, a
/// Terminal tab it no longer shows, or a request it does not serve), which
/// stay accurate as the socket's rules change.
fn admin_socket_refusal(kind: SocketKind, response: &serde_json::Value) -> Option<String> {
    if kind != SocketKind::Admin {
        return None;
    }
    tilo_control::client::refusal_of_process(
        &tilo_control::client::ControlSocket::Admin(PathBuf::new()),
        response,
    )
    .map(|message| format!("tilo-control: {message}"))
}

/// A next step for a refusal the compositor answered with.
fn error_hint(code: &str) -> Option<&'static str> {
    match code {
        "session_locked" => Some("unlock the session at the device, then retry"),
        _ => None,
    }
}

/// Internal representation of a parsed CLI invocation. Built by
/// [`parse_args`]; consumed by `main` to produce the JSON command +
/// post-response printout.
#[derive(Debug, Clone, PartialEq)]
enum Command {
    ListTargets,
    /// The targets a person reads a name on, as `list-targets` lists them: `snapshot` alone.
    Labelled,
    Click {
        name: String,
        /// `name` is the control's identity (`click --identity ID`): what it does or, for a
        /// control its view answers itself, its view's key, the same in every language.
        by_identity: bool,
    },
    ClickAt {
        x: f64,
        y: f64,
    },
    Drag {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        steps: Option<u32>,
        /// The button held through the drag (`left`, `right` or `middle`); the left one when
        /// `None`.
        button: Option<String>,
    },
    /// A mouse wheel turned at `(x, y)`, `dy` notches up (positive) and `dx` across, with the
    /// modifiers held while it turns: Ctrl and a wheel zoom a canvas.
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        ctrl: bool,
        shift: bool,
        alt: bool,
        logo: bool,
    },
    Key {
        key: String,
    },
    Type {
        text: String,
    },
    Modifiers {
        ctrl: bool,
        shift: bool,
        alt: bool,
        logo: bool,
    },
    Snapshot {
        path: String,
    },
    /// Unlock the session from here, as an accepted password does.
    Unlock,
    /// A touchpad swipe; the shell takes three fingers or more.
    Swipe {
        fingers: u32,
        dx: f64,
        dy: f64,
        steps: Option<u32>,
    },
    /// A touchpad pinch to absolute `scale`.
    Pinch {
        fingers: u32,
        scale: f64,
        steps: Option<u32>,
    },
    /// Attach (`on`) or detach (`off`) a viewer of a headless session.
    Watch {
        watching: bool,
    },
    StateDump {
        pretty: bool,
        /// `--history`: keep the workspaces' append-only history (effect
        /// receipts, task audit trails), which the dump leaves out by default.
        history: bool,
    },
    /// The open windows in the desktop's own terms: workspace, strip, window
    /// group, tab, as the `windows` op answers them.
    Windows {
        json: bool,
    },
    Raw {
        json: String,
    },
}

impl Command {
    /// Whether the command belongs to the action model, which the device
    /// admin's control socket serves; everything else is synthetic input or
    /// capture, which only a development session's test-control socket takes.
    const fn is_semantic(&self) -> bool {
        matches!(
            self,
            Self::StateDump { .. } | Self::Windows { .. } | Self::Raw { .. }
        )
    }

    /// Whether the command is input the desktop answers on screen: the command returns once the
    /// screen shows its effect ([`settle`]), so the next command acts on what it changed (a
    /// `type` after the `click` that opens a field types into that field).
    const fn is_input(&self) -> bool {
        matches!(
            self,
            Self::Click { .. }
                | Self::ClickAt { .. }
                | Self::Drag { .. }
                | Self::Wheel { .. }
                | Self::Key { .. }
                | Self::Type { .. }
                | Self::Swipe { .. }
                | Self::Pinch { .. }
        )
    }
}

/// How many frames the session has presented, as its `windows` op counts them.
fn frames_presented(stream: &mut tilo_files::native::socket::Stream) -> Option<u64> {
    round_trip(stream, r#"{"op":"windows","rows":false}"#)
        .ok()?
        .pointer("/answer/frames")?
        .as_u64()
}

/// Wait until the screen shows what the input just sent did: the desktop draws its first frame
/// after `before`, then draws no new one for [`SETTLED`]. Input that changes nothing on screen
/// draws nothing, so the first frame is waited for only [`FIRST_FRAME`]; an animation that never
/// rests (a spinner) is waited out for [`LONGEST`] at most.
fn settle(stream: &mut tilo_files::native::socket::Stream, before: u64) {
    use std::time::{Duration, Instant};
    /// How long the desktop has to start answering input on screen.
    const FIRST_FRAME: Duration = Duration::from_millis(500);
    /// How long without a new frame is a screen at rest: several refreshes.
    const SETTLED: Duration = Duration::from_millis(120);
    /// The longest a command waits for the screen to come to rest.
    const LONGEST: Duration = Duration::from_secs(3);
    let began = Instant::now();
    let (mut seen, mut changed) = (before, None::<Instant>);
    while began.elapsed() < LONGEST {
        let Some(now) = frames_presented(stream) else {
            return;
        };
        if now != seen {
            seen = now;
            changed = Some(Instant::now());
        }
        match changed {
            Some(at) if at.elapsed() >= SETTLED => return,
            None if began.elapsed() >= FIRST_FRAME => return,
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// The session's answer to `cmd_json`. A click on a target by name that the screen does not show
/// yet is asked again until it does, for [`TARGET_APPEARS_WITHIN`] at most: a window that has just
/// opened draws its frame before its controls are laid out, and the person waits for the button
/// they mean as well.
fn answer_once_shown(
    stream: &mut tilo_files::native::socket::Stream,
    command: &Command,
    cmd_json: &str,
) -> std::io::Result<serde_json::Value> {
    let began = std::time::Instant::now();
    loop {
        let response = round_trip(stream, cmd_json)?;
        let unknown = response
            .pointer("/error/code")
            .and_then(serde_json::Value::as_str)
            == Some("unknown_target");
        if !(unknown
            && matches!(command, Command::Click { .. })
            && began.elapsed() < TARGET_APPEARS_WITHIN)
        {
            return Ok(response);
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// The longest a click waits for the target it names to be on screen.
const TARGET_APPEARS_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// Top-level CLI invocation — the `--socket` override, if given, + the
/// parsed subcommand. The effective path is settled by [`resolve_socket`].
#[derive(Debug, Clone, PartialEq)]
struct Invocation {
    socket: Option<PathBuf>,
    command: Command,
}

/// Argv parse error; the `(code, message)` shape mirrors the wire's
/// `Response::Err`.
#[derive(Debug, Clone, PartialEq)]
enum ParseError {
    /// Caller asked for help — print usage and exit 0.
    Help,
    /// Invalid input — print message to stderr and exit 2.
    Usage(String),
}

/// Parse `argv` (without the program name) into an [`Invocation`]. Accepts
/// `--socket PATH` anywhere before the subcommand; subcommand arguments are
/// positional and required, with optional trailing args matched per-subcommand.
/// Scan `argv` for `--help`/`-h` and `--socket PATH`, which may appear
/// anywhere before the subcommand; everything else is returned as
/// positional args. Split out of [`parse_args`] to keep it short.
fn parse_global_flags(argv: &[String]) -> Result<(Option<PathBuf>, Vec<String>), ParseError> {
    let mut socket: Option<PathBuf> = None;
    let mut positional: Vec<String> = Vec::with_capacity(argv.len());
    let mut iter = argv.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--help" | "-h" => return Err(ParseError::Help),
            "--socket" => {
                let val = iter.next().ok_or_else(|| {
                    ParseError::Usage("--socket requires a path argument".to_string())
                })?;
                socket = Some(PathBuf::from(val));
            }
            other => positional.push(other.to_string()),
        }
    }
    Ok((socket, positional))
}

fn parse_watch(arg: Option<&String>) -> Result<Command, ParseError> {
    match arg.map(String::as_str) {
        Some("on") => Ok(Command::Watch { watching: true }),
        Some("off") => Ok(Command::Watch { watching: false }),
        _ => Err(ParseError::Usage("watch requires on or off".to_string())),
    }
}

fn parse_args(argv: &[String]) -> Result<Invocation, ParseError> {
    let (socket, positional) = parse_global_flags(argv)?;
    let mut iter = positional.iter();
    let op = iter
        .next()
        .ok_or_else(|| ParseError::Usage("missing subcommand".to_string()))?;

    let command = match op.as_str() {
        "list-targets" => Command::ListTargets,
        "click" => {
            let mut name = iter
                .next()
                .ok_or_else(|| ParseError::Usage("click NAME requires a name".to_string()))?;
            let by_identity = name == "--identity";
            if by_identity {
                name = iter.next().ok_or_else(|| {
                    ParseError::Usage("click --identity ID requires an identity".to_string())
                })?;
            }
            Command::Click {
                name: name.clone(),
                by_identity,
            }
        }
        "click-at" => {
            let x = next_f64(&mut iter, "click-at X Y requires X")?;
            let y = next_f64(&mut iter, "click-at X Y requires Y")?;
            Command::ClickAt { x, y }
        }
        "drag" => parse_drag(&mut iter)?,
        "wheel" => parse_wheel(&mut iter)?,
        "swipe" | "pinch" => parse_gesture(op, &mut iter)?,
        "key" => {
            let key = iter
                .next()
                .ok_or_else(|| ParseError::Usage("key KEY requires a key name".to_string()))?;
            Command::Key { key: key.clone() }
        }
        "type" => {
            let text = iter
                .next()
                .ok_or_else(|| ParseError::Usage("type TEXT requires text".to_string()))?;
            Command::Type { text: text.clone() }
        }
        "modifiers" => {
            let flags = iter.next().map_or("", String::as_str);
            let (ctrl, shift, alt, logo) = parse_modifier_flags(flags)?;
            Command::Modifiers {
                ctrl,
                shift,
                alt,
                logo,
            }
        }
        // `screenshot PATH` writes a PNG; `snapshot` alone prints what the screen offers as
        // text (the targets, as `list-targets`), and `snapshot PATH`, its older spelling, is the
        // PNG still.
        "screenshot" => {
            let path = iter.next().ok_or_else(|| {
                ParseError::Usage("screenshot PATH requires a path for the PNG".to_string())
            })?;
            Command::Snapshot { path: path.clone() }
        }
        "snapshot" => match iter.next() {
            Some(path) => Command::Snapshot { path: path.clone() },
            None => Command::Labelled,
        },
        "unlock" => Command::Unlock,
        "watch" => parse_watch(iter.next())?,
        "state-dump" | "windows" => parse_state_read(op, &mut iter)?,
        "raw" => {
            let json = iter.next().ok_or_else(|| {
                ParseError::Usage("raw '<json>' requires the JSON payload".to_string())
            })?;
            Command::Raw { json: json.clone() }
        }
        other => {
            return Err(ParseError::Usage(format!(
                "unknown subcommand `{other}` (try --help)"
            )));
        }
    };

    Ok(Invocation { socket, command })
}

/// Parse `drag X1 Y1 X2 Y2 [STEPS] [--button left|right|middle]`.
fn parse_drag<'a>(iter: &mut impl Iterator<Item = &'a String>) -> Result<Command, ParseError> {
    let x1 = next_f64(iter, "drag X1 Y1 X2 Y2 [STEPS] [--button B]")?;
    let y1 = next_f64(iter, "drag X1 Y1 X2 Y2 [STEPS] [--button B]")?;
    let x2 = next_f64(iter, "drag X1 Y1 X2 Y2 [STEPS] [--button B]")?;
    let y2 = next_f64(iter, "drag X1 Y1 X2 Y2 [STEPS] [--button B]")?;
    let mut steps = None;
    let mut button = None;
    while let Some(arg) = iter.next() {
        if arg == "--button" {
            let name = iter.next().ok_or_else(|| {
                ParseError::Usage("drag --button takes left, right or middle".to_string())
            })?;
            if !matches!(name.as_str(), "left" | "right" | "middle") {
                return Err(ParseError::Usage(format!(
                    "drag --button is left, right or middle, not `{name}`"
                )));
            }
            button = Some(name.clone());
        } else {
            steps = Some(
                arg.parse::<u32>()
                    .map_err(|e| ParseError::Usage(format!("drag STEPS must be u32 ({e})")))?,
            );
        }
    }
    Ok(Command::Drag {
        x1,
        y1,
        x2,
        y2,
        steps,
        button,
    })
}

/// Parse `wheel X Y DY [DX] [--with FLAGS]`.
fn parse_wheel<'a>(iter: &mut impl Iterator<Item = &'a String>) -> Result<Command, ParseError> {
    const USAGE: &str = "wheel X Y DY [DX] [--with FLAGS]";
    let x = next_f64(iter, USAGE)?;
    let y = next_f64(iter, USAGE)?;
    let dy = next_f64(iter, USAGE)?;
    let mut dx = 0.0;
    let mut flags = (false, false, false, false);
    while let Some(arg) = iter.next() {
        if arg == "--with" {
            let given = iter.next().ok_or_else(|| {
                ParseError::Usage(
                    "wheel --with takes a comma-separated subset of ctrl,shift,alt,logo"
                        .to_string(),
                )
            })?;
            flags = parse_modifier_flags(given)?;
        } else {
            dx = arg
                .parse::<f64>()
                .map_err(|e| ParseError::Usage(format!("wheel DX must be a number ({e})")))?;
        }
    }
    let (ctrl, shift, alt, logo) = flags;
    Ok(Command::Wheel {
        x,
        y,
        dx,
        dy,
        ctrl,
        shift,
        alt,
        logo,
    })
}

/// Parse `state-dump [--pretty] [--history]` and `windows [--json]`, the
/// two reads of the session's state.
fn parse_state_read<'a>(
    op: &str,
    iter: &mut impl Iterator<Item = &'a String>,
) -> Result<Command, ParseError> {
    let flags: &[&str] = if op == "windows" {
        &["--json"]
    } else {
        &["--pretty", "--history"]
    };
    let mut set = [false; 2];
    for rest in iter.by_ref() {
        let Some(index) = flags.iter().position(|flag| rest == flag) else {
            return Err(ParseError::Usage(format!(
                "{op}: unknown flag `{rest}` (only {})",
                flags.join(", ")
            )));
        };
        if let Some(slot) = set.get_mut(index) {
            *slot = true;
        }
    }
    let [first, history] = set;
    Ok(if op == "windows" {
        Command::Windows { json: first }
    } else {
        Command::StateDump {
            pretty: first,
            history,
        }
    })
}

/// Parse `swipe` and `pinch`. Split out of [`parse_args`] to keep it short.
fn parse_gesture<'a>(
    op: &str,
    iter: &mut impl Iterator<Item = &'a String>,
) -> Result<Command, ParseError> {
    const SWIPE: &str = "swipe FINGERS DX DY [STEPS]";
    const PINCH: &str = "pinch FINGERS SCALE [STEPS]";
    if op == "swipe" {
        let fingers = next_u32(iter, SWIPE)?;
        let dx = next_f64(iter, SWIPE)?;
        let dy = next_f64(iter, SWIPE)?;
        let steps = optional_u32(iter, SWIPE)?;
        return Ok(Command::Swipe {
            fingers,
            dx,
            dy,
            steps,
        });
    }
    let fingers = next_u32(iter, PINCH)?;
    let scale = next_f64(iter, PINCH)?;
    let steps = optional_u32(iter, PINCH)?;
    Ok(Command::Pinch {
        fingers,
        scale,
        steps,
    })
}

/// Pull the next argv slot and parse it as `f64`. Helper for the
/// `click-at` / `drag` subcommands so each missing-arg / parse-failure
/// path reads as one line at the call site.
fn next_f64<'a>(
    iter: &mut impl Iterator<Item = &'a String>,
    err_msg: &str,
) -> Result<f64, ParseError> {
    let raw = iter
        .next()
        .ok_or_else(|| ParseError::Usage(err_msg.to_string()))?;
    raw.parse::<f64>()
        .map_err(|e| ParseError::Usage(format!("{err_msg} — `{raw}` is not a number ({e})")))
}

fn next_u32<'a>(
    iter: &mut impl Iterator<Item = &'a String>,
    err_msg: &str,
) -> Result<u32, ParseError> {
    let raw = iter
        .next()
        .ok_or_else(|| ParseError::Usage(err_msg.to_string()))?;
    raw.parse::<u32>()
        .map_err(|e| ParseError::Usage(format!("{err_msg} — `{raw}` is not a count ({e})")))
}

fn optional_u32<'a>(
    iter: &mut impl Iterator<Item = &'a String>,
    err_msg: &str,
) -> Result<Option<u32>, ParseError> {
    let mut rest = iter.peekable();
    if rest.peek().is_none() {
        return Ok(None);
    }
    next_u32(&mut rest, err_msg).map(Some)
}

/// Parse `"ctrl,shift"` into `(ctrl, shift, alt, logo)`. Empty string
/// clears every flag. Unknown flag names error out so a typo doesn't
/// silently drop a modifier on the next chord.
fn parse_modifier_flags(s: &str) -> Result<(bool, bool, bool, bool), ParseError> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut logo = false;
    if s.is_empty() {
        return Ok((false, false, false, false));
    }
    for raw in s.split(',') {
        match raw.trim() {
            "ctrl" => ctrl = true,
            "shift" => shift = true,
            "alt" => alt = true,
            "logo" => logo = true,
            other => {
                return Err(ParseError::Usage(format!(
                    "modifiers: unknown flag `{other}` (allowed: ctrl,shift,alt,logo)"
                )));
            }
        }
    }
    Ok((ctrl, shift, alt, logo))
}

/// The wire payload of a pointer command the other subcommands do not share: a drag with its
/// button, a wheel with its modifiers.
fn pointer_to_wire(cmd: &Command) -> serde_json::Value {
    use serde_json::json;
    match cmd {
        Command::Drag {
            x1,
            y1,
            x2,
            y2,
            steps,
            button,
        } => {
            let mut v = json!({
                "op": "drag",
                "x_from": x1,
                "y_from": y1,
                "x_to": x2,
                "y_to": y2,
            });
            if let Some(obj) = v.as_object_mut() {
                if let Some(s) = steps {
                    obj.insert("steps".to_string(), json!(s));
                }
                if let Some(button) = button {
                    obj.insert("button".to_string(), json!(button));
                }
            }
            v
        }
        Command::Wheel {
            x,
            y,
            dx,
            dy,
            ctrl,
            shift,
            alt,
            logo,
        } => json!({
            "op": "scroll",
            "unit": "notch",
            "x": x,
            "y": y,
            "dx": dx,
            "dy": dy,
            "ctrl": ctrl,
            "shift": shift,
            "alt": alt,
            "logo": logo,
        }),
        _ => serde_json::Value::Null,
    }
}

/// Build the JSON wire payload for a parsed [`Command`]. For `raw`
/// the caller's JSON is used verbatim; every other variant serialises
/// through `serde_json::to_string`.
fn command_to_wire(cmd: &Command) -> Result<String, ParseError> {
    use serde_json::json;
    let value = match cmd {
        Command::ListTargets | Command::Labelled => json!({ "op": "list_targets" }),
        Command::Click {
            name,
            by_identity: true,
        } => json!({ "op": "click_named", "identity": name }),
        Command::Click {
            name,
            by_identity: false,
        } => json!({ "op": "click_named", "name": name }),
        Command::ClickAt { x, y } => json!({ "op": "click_at", "x": x, "y": y }),
        Command::Drag { .. } | Command::Wheel { .. } => pointer_to_wire(cmd),
        Command::Key { key } => json!({ "op": "key", "key": key }),
        Command::Type { text } => json!({ "op": "type", "text": text }),
        Command::Modifiers {
            ctrl,
            shift,
            alt,
            logo,
        } => json!({
            "op": "modifiers",
            "ctrl": ctrl,
            "shift": shift,
            "alt": alt,
            "logo": logo,
        }),
        Command::Snapshot { path } => json!({ "op": "snapshot", "path": path }),
        Command::Unlock => json!({ "op": "unlock" }),
        Command::Swipe {
            fingers,
            dx,
            dy,
            steps,
        } => json!({ "op": "swipe", "fingers": fingers, "dx": dx, "dy": dy, "steps": steps }),
        Command::Pinch {
            fingers,
            scale,
            steps,
        } => json!({ "op": "pinch", "fingers": fingers, "scale": scale, "steps": steps }),
        Command::Watch { watching } => json!({ "op": "watch", "watching": watching }),
        Command::StateDump { history: true, .. } => {
            json!({ "op": "state_dump", "include_history": true })
        }
        Command::StateDump { .. } => json!({ "op": "state_dump" }),
        Command::Windows { .. } => json!({ "op": "windows" }),
        Command::Raw { json } => {
            // Validate here: a `parse_error` from the compositor can't tell
            // the caller whether their shell quoting or the payload was wrong.
            return serde_json::from_str::<serde_json::Value>(json)
                .map(|_| json.clone())
                .map_err(|e| ParseError::Usage(format!("raw: payload is not valid JSON ({e})")));
        }
    };
    Ok(value.to_string())
}

/// Print the compositor's response in the format each subcommand
/// expects. Returns the process exit code (0 on `ok`/`targets`/`state`,
/// 1 on `err`).
/// `Response::Targets(Vec<TargetEntry>)` serialises as `{"targets": [...]}`.
/// Print one per line as `NAME  (X, Y, W, H)`. Split out of
/// [`print_response`] to keep it short.
fn print_list_targets(response: &serde_json::Value) {
    let targets = response
        .get("targets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for entry in targets {
        let name = entry.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let rect = entry
            .get("rect")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(serde_json::Value::as_f64)
                    .map(|f| format!("{f:.0}"))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let r = if let [r0, r1, r2, r3] = rect.as_slice() {
            format!("({r0}, {r1}, {r2}, {r3})")
        } else {
            "(?)".to_string()
        };
        // What the control is, where its window says: what `click --identity` names it by,
        // quoted, its unit separators escaped.
        match entry.get("identity").and_then(|v| v.as_str()) {
            Some(identity) => println!("{name}  {r}  identity={identity:?}"),
            None => println!("{name}  {r}"),
        }
    }
}

/// Whether a target's name is one a person reads, rather than the path of a part that carries
/// no label, which the session names it by instead (`fcxy4mu5.18~zzd3yipu.2405~...`): one word of
/// lowercase letters and digits, then parts joined by `.` and `~`.
fn is_label(name: &str) -> bool {
    let Some((head, rest)) = name.split_once('.') else {
        return true;
    };
    let path = head.len() == 8
        && head
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && rest.starts_with(|c: char| c.is_ascii_digit())
        && !name.contains(char::is_whitespace);
    !path
}

/// What `snapshot` prints: each labelled target as `NAME  (X, Y, W, H)`, indented by how deep it
/// stands in a tree it is a row of, then how many targets carry no label.
fn print_labelled(response: &serde_json::Value) {
    let targets = response
        .get("targets")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut unlabelled: usize = 0;
    for entry in &targets {
        let name = entry.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if !is_label(name) {
            unlabelled = unlabelled.saturating_add(1);
            continue;
        }
        let rect: Vec<String> = entry
            .get("rect")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_f64)
            .map(|f| format!("{f:.0}"))
            .collect();
        let depth = entry
            .get("level")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let indent = "  ".repeat(usize::try_from(depth).unwrap_or(0));
        let selected = if entry.get("selected") == Some(&serde_json::Value::Bool(true)) {
            "  [selected]"
        } else {
            ""
        };
        println!("{indent}{name}  ({}){selected}", rect.join(", "));
    }
    if unlabelled > 0 {
        println!("({unlabelled} targets without a label: list-targets shows them)");
    }
}

fn print_response(cmd: &Command, response: &serde_json::Value) -> u8 {
    if let Some(err) = response.get("error") {
        let code = err
            .get("code")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        let msg = err.get("message").and_then(|v| v.as_str()).unwrap_or("");
        eprintln!("error [{code}]: {msg}");
        if let Some(hint) = error_hint(code) {
            eprintln!("hint: {hint}");
        }
        return 1;
    }
    match cmd {
        Command::ListTargets => print_list_targets(response),
        Command::Labelled => print_labelled(response),
        Command::StateDump { pretty, .. } => {
            // `Response::State` serialises as `{"state": {...}}`; print the
            // inner object so consumers can pipe to `jq .workspace_tree`
            // without an outer level.
            let inner = response
                .get("state")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let out = if *pretty {
                serde_json::to_string_pretty(&inner).unwrap_or_else(|_| inner.to_string())
            } else {
                inner.to_string()
            };
            println!("{out}");
        }
        Command::Windows { json } => print_windows(response, *json),
        Command::Snapshot { path } => {
            // The wire's `Ok { frame }` doesn't echo the path back, so print
            // it here to make `snapshot /tmp/x.png | xclip` work.
            println!("{path}");
        }
        Command::Unlock => {
            let was_locked =
                response.pointer("/ok/was_locked") == Some(&serde_json::Value::Bool(true));
            println!("{}", if was_locked { "unlocked" } else { "not locked" });
        }
        Command::Click { .. }
        | Command::ClickAt { .. }
        | Command::Drag { .. }
        | Command::Wheel { .. }
        | Command::Swipe { .. }
        | Command::Pinch { .. }
        | Command::Key { .. }
        | Command::Type { .. }
        | Command::Modifiers { .. }
        | Command::Watch { .. } => {
            // Plain Ok response — emit the canonical "ok" string.
            println!("ok");
        }
        Command::Raw { .. } => {
            // For raw passthrough, dump the response JSON verbatim
            // so the caller can pipe it into `jq` without
            // post-processing.
            println!("{response}");
        }
    }
    0
}

/// Print the `windows` op's rows.
fn print_windows(response: &serde_json::Value, json: bool) {
    let windows = response
        .get("answer")
        .and_then(|answer| answer.get("windows"))
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    if json {
        println!("{}", serde_json::Value::Array(windows));
    } else if windows.is_empty() {
        println!("no windows are open");
    } else {
        for window in &windows {
            let field = |name: &str| {
                window.get(name).map_or_else(String::new, |v| match v {
                    serde_json::Value::String(text) => text.clone(),
                    other => other.to_string(),
                })
            };
            let active = if window.get("active") == Some(&serde_json::Value::Bool(true)) {
                "*"
            } else {
                " "
            };
            // Where the frame draws the window, which is what a tool aiming
            // at it aims at: `x,y wxh`, and nothing for a tab no window fills.
            let rect = window
                .get("rect")
                .and_then(serde_json::Value::as_array)
                .map(|rect| {
                    let n = |at: usize| {
                        rect.get(at)
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or_default()
                    };
                    format!("  at {},{} {}x{}", n(0), n(1), n(2), n(3))
                })
                .unwrap_or_default();
            println!(
                "{active} {}/{}  group {}  tab {}  {}  {}{rect}",
                field("workspace"),
                field("strip"),
                field("group"),
                field("tab"),
                field("app_id"),
                field("title"),
            );
        }
    }
}

/// Print the CLI usage banner to stdout. Mirrors the module-level
/// docstring's subcommand table.
fn print_usage() {
    println!(
        "tilo-control — drive a running Tilo desktop\n\
         \n\
         Usage:\n\
         \x20 tilo-control [--socket PATH] <subcommand> [args]\n\
         \n\
         The action model — the typed actions behind the launcher, the palette, settings\n\
         and every app — is the way to drive a desktop: `tilo action list` and `tilo do`\n\
         send its frames to the desktop's control socket. The desktop serves\n\
         $XDG_RUNTIME_DIR/tilo-session/admin-control.sock to the device admin (the account\n\
         that set the device up, over its own login or ssh) once first login is complete.\n\
         A set $TILO_TEST_CONTROL, or --socket, sends every subcommand there instead, and\n\
         so does a session `cargo headless` started from the checkout this runs in.\n\
         \n\
         \x20 windows [--json]              open windows: workspace/strip, group, tab, app\n\
         \x20                               (`*` marks the one in front)\n\
         \x20 state-dump [--pretty] [--history]\n\
         \x20                               the whole workspace_tree + chrome as JSON;\n\
         \x20                               --history keeps effect receipts and audit\n\
         \x20                               trails, which grow with every action\n\
         \x20 raw '<json>' | raw -          one request line as it is (`-`: read from stdin):\n\
         \x20                               an action frame for a console app (the\n\
         \x20                               installer, the greeter)\n\
         \n\
         For example: `tilo open notes`, then `windows` shows its window.\n\
         \n\
         Synthetic input and capture (development sessions only: a dev-overrides build\n\
         started with $TILO_TEST_CONTROL; default $XDG_RUNTIME_DIR/tilo-session/test-control.sock).\n\
         Prefer the action model; these exist for testing pointer, hit-testing and painting:\n\
         \x20 list-targets                  print every target as `NAME  (X, Y, W, H)`\n\
         \x20 click NAME                    click_named\n\
         \x20 click --identity ID           click_named, by the control's identity\n\
         \x20 click-at X Y                  click_at\n\
         \x20 drag X1 Y1 X2 Y2 [STEPS] [--button left|right|middle]\n\
         \x20                               drag with that button held (left by default)\n\
         \x20 wheel X Y DY [DX] [--with FLAGS]\n\
         \x20                               turn the wheel at X Y, DY notches up, holding\n\
         \x20                               FLAGS (ctrl,shift,alt,logo) while it turns\n\
         \x20 swipe FINGERS DX DY [STEPS]   touchpad swipe through the shell's gesture tracker\n\
         \x20 pinch FINGERS SCALE [STEPS]   touchpad pinch to an absolute scale\n\
         \x20 key KEY                       key (named like `Enter`, or single char)\n\
         \x20 type TEXT                     type each character in TEXT\n\
         \x20 modifiers FLAGS               comma-separated subset of ctrl,shift,alt,logo\n\
         \x20                               (empty string clears all)\n\
         \x20 snapshot                      what the screen offers, as text: its targets\n\
         \x20 screenshot PATH               write a PNG of the screen to PATH; answers once\n\
         \x20                               the file is complete, and is refused while the\n\
         \x20                               session is locked (`snapshot PATH` too)\n\
         \x20 unlock                        unlock the session, as an accepted password does\n\
         \x20 watch on|off                  headless: rasterize every frame for a viewer, or stop"
    );
}

fn main() -> ExitCode {
    // A downstream `head -5` closes its read end before we finish writing,
    // and Rust's default panic-on-EPIPE turns that routine pipe into a
    // process abort. Restoring SIGPIPE's default disposition makes the next
    // failed write exit 141 like every other unix tool.
    //
    // SAFETY: `signal` with `SIG_DFL` is async-signal-safe; we run
    // before any thread is spawned, so no other code observes the
    // change mid-flight.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }

    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut invocation = match parse_args(&argv) {
        Ok(inv) => inv,
        Err(ParseError::Help) => {
            print_usage();
            return ExitCode::SUCCESS;
        }
        Err(ParseError::Usage(msg)) => {
            eprintln!("tilo-control: {msg}");
            return ExitCode::from(2);
        }
    };
    // `raw -` reads its line from stdin, so a frame carrying a secret never reaches argv.
    if let Command::Raw { json } = &mut invocation.command
        && json == "-"
    {
        use std::io::Read as _;
        json.clear();
        if std::io::stdin().lock().read_to_string(json).is_err() {
            eprintln!("tilo-control: raw -: could not read the request from stdin");
            return ExitCode::from(2);
        }
        json.truncate(json.trim_end().len());
    }

    let cmd_json = match command_to_wire(&invocation.command) {
        Ok(j) => j,
        // `command_to_wire` never produces `Help` — degrade like a usage
        // error rather than assert a state that would need main to panic.
        Err(ParseError::Help) => {
            eprintln!("tilo-control: internal error: unexpected help state");
            return ExitCode::from(2);
        }
        Err(ParseError::Usage(msg)) => {
            eprintln!("tilo-control: {msg}");
            return ExitCode::from(2);
        }
    };

    let (socket, kind) = match resolve_socket(
        invocation.socket.clone(),
        std::env::var_os(TEST_CONTROL_ENV),
        std::env::var_os("XDG_RUNTIME_DIR"),
        invocation.command.is_semantic(),
        std::env::current_dir()
            .ok()
            .and_then(|dir| checkout_session(&dir)),
    ) {
        Ok(resolved) => resolved,
        Err(ParseError::Usage(msg)) => {
            eprintln!("tilo-control: {msg}");
            return ExitCode::from(2);
        }
        Err(ParseError::Help) => {
            eprintln!("tilo-control: internal error: unexpected help state");
            return ExitCode::from(2);
        }
    };
    let mut stream = match connect(&socket) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("tilo-control: connect {}: {e}", socket.display());
            eprintln!("hint: {}", connect_hint(kind, &e));
            return ExitCode::from(2);
        }
    };

    let before = if invocation.command.is_input() {
        frames_presented(&mut stream)
    } else {
        None
    };
    let response = match answer_once_shown(&mut stream, &invocation.command, &cmd_json) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("tilo-control: socket round-trip: {e}");
            return ExitCode::from(2);
        }
    };
    if let Some(before) = before
        && response.get("ok").is_some()
    {
        settle(&mut stream, before);
    }
    if let Some(refusal) = admin_socket_refusal(kind, &response) {
        eprintln!("{refusal}");
        return ExitCode::from(1);
    }
    let code = print_response(&invocation.command, &response);
    if code == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(code)
    }
}

#[cfg(test)]
mod tests {
    //! Pure-logic argv-parsing tests: every subcommand's parse path, the
    //! resulting `Command` variant, and the wire payload's schema. The
    //! socket protocol itself is covered in
    //! `shell::test_control::tests`.
    use super::*;

    /// The admin socket's refusal is shown in its own words, so the reason
    /// a person reads is the one the desktop applied.
    #[test]
    fn an_admin_socket_refusal_is_shown_in_the_desktops_words() {
        let refused = serde_json::json!({"error": {
            "code": "not_permitted",
            "message": "programs inside a sandboxed app can't use tilo-control"
        }});
        assert_eq!(
            admin_socket_refusal(SocketKind::Admin, &refused).as_deref(),
            Some("tilo-control: programs inside a sandboxed app can't use tilo-control")
        );
        assert_eq!(admin_socket_refusal(SocketKind::Named, &refused), None);
        let other = serde_json::json!({"error": {"code": "unknown_action", "message": ""}});
        assert_eq!(admin_socket_refusal(SocketKind::Admin, &other), None);
    }

    /// Ids join their parts with U+001F, which a terminal draws as nothing:
    /// the table ran the parts and the columns together. Each part shows,
    /// the columns line up, and what is shown invokes the same action.
    fn parse(args: &[&str]) -> Result<Invocation, ParseError> {
        let owned: Vec<String> = args.iter().map(std::string::ToString::to_string).collect();
        parse_args(&owned)
    }

    #[test]
    fn touchpad_gestures_parse_with_optional_steps() {
        let cases: Vec<(&[&str], Command)> = vec![
            (
                &["swipe", "3", "-240", "0"],
                Command::Swipe {
                    fingers: 3,
                    dx: -240.0,
                    dy: 0.0,
                    steps: None,
                },
            ),
            (
                &["pinch", "4", "0.5", "6"],
                Command::Pinch {
                    fingers: 4,
                    scale: 0.5,
                    steps: Some(6),
                },
            ),
        ];
        for (args, want) in cases {
            assert_eq!(parse(args).unwrap().command, want, "case {args:?}");
        }
        assert!(
            parse(&["swipe", "3", "-240"]).is_err(),
            "a swipe needs both axes"
        );
        assert!(
            parse(&["pinch", "three", "0.5"]).is_err(),
            "fingers are a count"
        );
    }

    /// The canvas's camera from a script: a wheel at a point with the modifiers held while it
    /// turns (Ctrl and a wheel zoom), and a drag with the middle button held (it pans).
    #[test]
    fn a_wheel_with_modifiers_and_a_middle_drag_parse_and_go_on_the_wire() {
        let parse = |argv: &[&str]| {
            let argv: Vec<String> = argv.iter().map(|s| (*s).to_string()).collect();
            parse_args(&argv).unwrap().command
        };
        let wheel = parse(&["wheel", "640", "400", "2", "--with", "ctrl"]);
        assert_eq!(
            wheel,
            Command::Wheel {
                x: 640.0,
                y: 400.0,
                dx: 0.0,
                dy: 2.0,
                ctrl: true,
                shift: false,
                alt: false,
                logo: false,
            }
        );
        let v: serde_json::Value = serde_json::from_str(&command_to_wire(&wheel).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "op": "scroll", "unit": "notch", "x": 640.0, "y": 400.0, "dx": 0.0, "dy": 2.0,
                "ctrl": true, "shift": false, "alt": false, "logo": false,
            })
        );
        assert!(matches!(
            parse(&["wheel", "1", "2", "-1", "3"]),
            Command::Wheel { dx, dy, ctrl: false, .. }
                if (dx - 3.0).abs() < f64::EPSILON && (dy + 1.0).abs() < f64::EPSILON
        ));
        let drag = parse(&["drag", "0", "0", "10", "20", "6", "--button", "middle"]);
        let v: serde_json::Value = serde_json::from_str(&command_to_wire(&drag).unwrap()).unwrap();
        assert_eq!(v["button"], "middle");
        assert_eq!(v["steps"], 6);
        let argv: Vec<String> = ["drag", "0", "0", "1", "1", "--button", "thumb"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert!(
            parse_args(&argv).is_err(),
            "a button the pointer has not is refused"
        );
    }

    #[test]
    fn malformed_invocations_are_usage_errors_and_help_is_its_own_variant() {
        let usage: [&[&str]; 6] = [
            &["click"],
            &["click-at", "nope", "200"],
            &["modifiers", "meta"],
            &["go-fishing"],
            &["--socket"],
            &["actions", "list"],
        ];
        for args in usage {
            let err = parse(args).unwrap_err();
            assert!(
                matches!(err, ParseError::Usage(_)),
                "case {args:?}: {err:?}"
            );
        }
        for flag in ["--help", "-h"] {
            assert_eq!(parse(&[flag]).unwrap_err(), ParseError::Help, "case {flag}");
        }
    }

    #[test]
    fn the_action_model_and_input_route_to_their_own_sockets() {
        for semantic in [&["state-dump"][..], &["windows"], &["windows", "--json"]] {
            assert!(
                parse(semantic).unwrap().command.is_semantic(),
                "{semantic:?}"
            );
        }
        for input in [
            &["click-at", "1", "2"][..],
            &["type", "x"],
            &["snapshot", "shot.png"],
            &["screenshot", "shot.png"],
            &["snapshot"],
            &["list-targets"],
        ] {
            assert!(!parse(input).unwrap().command.is_semantic(), "{input:?}");
        }
        assert!(parse(&["windows", "--pretty"]).is_err());
    }

    #[test]
    fn state_dump_takes_history_beside_pretty() {
        assert_eq!(
            parse(&["state-dump", "--history", "--pretty"])
                .unwrap()
                .command,
            Command::StateDump {
                pretty: true,
                history: true,
            }
        );
        assert!(parse(&["state-dump", "--json"]).is_err());
    }

    #[test]
    fn socket_resolution_prefers_flag_then_env_then_runtime_dir() {
        let flag = Some(PathBuf::from("/flag.sock"));
        let env = Some(OsString::from("/env.sock"));
        let runtime = Some(OsString::from("/run/user/1000"));
        for semantic in [true, false] {
            assert_eq!(
                resolve_socket(flag.clone(), env.clone(), runtime.clone(), semantic, None).unwrap(),
                (PathBuf::from("/flag.sock"), SocketKind::Named)
            );
            assert_eq!(
                resolve_socket(None, env.clone(), runtime.clone(), semantic, None).unwrap(),
                (PathBuf::from("/env.sock"), SocketKind::Named)
            );
        }
        // The action model needs no environment: it goes to the admin socket.
        assert_eq!(
            resolve_socket(None, None, runtime.clone(), true, None).unwrap(),
            (
                PathBuf::from("/run/user/1000/tilo-session/admin-control.sock"),
                SocketKind::Admin
            )
        );
        assert_eq!(
            resolve_socket(None, None, runtime, false, None).unwrap(),
            (
                PathBuf::from("/run/user/1000/tilo-session/test-control.sock"),
                SocketKind::TestControl
            )
        );

        // No usable runtime dir means no default rather than /tmp.
        for runtime in [
            None,
            Some(OsString::new()),
            Some(OsString::from("relative")),
        ] {
            // An empty TILO_TEST_CONTROL counts as unset, not as a path.
            let err = resolve_socket(None, Some(OsString::new()), runtime, true, None).unwrap_err();
            let ParseError::Usage(message) = err else {
                panic!("expected a usage error, got {err:?}");
            };
            assert!(message.contains("--socket"), "{message}");
            assert!(message.contains("TILO_TEST_CONTROL"), "{message}");
        }
    }

    #[test]
    fn screenshot_writes_a_png_and_snapshot_alone_prints_the_targets() {
        let png = Command::Snapshot {
            path: "shot.png".into(),
        };
        assert_eq!(parse(&["screenshot", "shot.png"]).unwrap().command, png);
        assert_eq!(parse(&["snapshot", "shot.png"]).unwrap().command, png);
        assert_eq!(parse(&["snapshot"]).unwrap().command, Command::Labelled);
        assert!(matches!(
            parse(&["screenshot"]).unwrap_err(),
            ParseError::Usage(_)
        ));
    }

    #[test]
    fn a_label_is_told_from_the_path_of_an_unlabelled_part() {
        for label in [
            "Tilo",
            "New note",
            "3:34 AM",
            "tab:Device",
            "1 of 2",
            "v1.2 notes",
        ] {
            assert!(is_label(label), "{label}");
        }
        for path in ["fcxy4mu5.18~zzd3yipu.2405~qrahog47", "fcxy4mu5.18"] {
            assert!(!is_label(path), "{path}");
        }
    }

    /// A session `cargo headless` started from a checkout is found from anywhere in it, and one
    /// that stopped (its socket gone) is not; a named socket still comes first.
    #[test]
    fn the_checkout_session_is_found_from_inside_the_checkout() {
        let checkout = std::env::temp_dir().join(format!("tilo-control-{}", std::process::id()));
        let state = checkout.join("target/headless");
        let deep = checkout.join("apps/tl/notes");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(&deep).unwrap();
        let socket = state.join("c.sock");
        let ready = format!("{{\"control\": {:?}}}", socket.display().to_string());
        std::fs::write(checkout.join(tilo_control::client::CHECKOUT_SESSION), ready).unwrap();
        assert_eq!(
            checkout_session(&deep),
            None,
            "no socket: the session stopped"
        );
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        assert_eq!(checkout_session(&deep), Some(socket.clone()));
        assert_eq!(
            resolve_socket(None, None, None, true, checkout_session(&deep)).unwrap(),
            (socket, SocketKind::Named)
        );
        assert_eq!(
            resolve_socket(
                None,
                Some(OsString::from("/env.sock")),
                None,
                true,
                checkout_session(&deep)
            )
            .unwrap()
            .0,
            PathBuf::from("/env.sock")
        );
        drop(listener);
        std::fs::remove_dir_all(&checkout).unwrap();
    }
}
