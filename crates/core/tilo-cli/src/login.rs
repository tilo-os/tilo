//! `tilo login <ticket>` and `tilo mcp`: this computer as one of the person's devices, for the agent
//! that runs here.
//!
//! The ticket comes from another device of the person's (`tilo device add` on one of their
//! computers, or the prompt "Set up with your agent" copies), and names that device's iroh endpoint
//! and a one-time secret ([`tilo_device_identity::login`]). `tilo login` loads or makes this
//! computer's one device key, dials the issuing device over the device action service
//! (`tilo-actions/1`), and calls the certify action there with the secret and its key. Once the
//! person approves, the answer is the certificate their root signed over this computer's key, with
//! the workspace and the device to enter it through: the login keeps them and enters
//! the workspace as the person, and tells the agent how to add Tilo's MCP server to itself. Nothing is asked of a web site.
//!
//! `tilo mcp` ([`crate::mcp`]) is the agent's MCP server over stdio, under the name `tilo`, acting
//! as that device.

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context as _, Result, anyhow, bail};
#[cfg(test)]
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use tilo_device_identity::login::{Direction, REPORTED, Step, Ticket};

use crate::agent::{self, Agent};
use crate::api::Calls;
pub(crate) use tilo_api::daemon::enter::{LOGIN_ENDED, NOT_LOGGED_IN, debug_why, host_of};
#[cfg(test)]
use tilo_api::daemon::enter::{choose_workspace, enter_said};
pub use tilo_device_identity::login::{Device, Place, served_device_key};

/// What Tilo's tools let the agent do, as it tells the person.
const WHAT_TILO_DOES: &str = "you are in their Tilo workspace as them, where they see you by \
     name with what you do: tilo_ls lists its apps and documents, tilo_read reads one, \
     tilo_do runs their actions, and tilo_do with path terminal#run runs a shell command \
     there, all of which History keeps as your run";

/// Whether a person's certificate names this computer's device key: it is one of their devices,
/// read without the key, so the process stays dumpable.
pub fn logged_in() -> bool {
    served_device_key(&crate::identity::paths()).is_some()
}

/// Whether a Tilo desktop runs in this login: its session serves the person's programs at its
/// API socket, which answers while it runs. A client naming a profile apart (a development
/// daemon's, a VM host's, a test's) talks to that profile's daemon, not this login's desktop, so
/// the desktop's socket answers nothing for it.
pub(crate) fn desktop_runs() -> bool {
    if tilo_device_identity::login::daemon::named_profile().is_some() {
        return false;
    }
    tilo_paths::login::session_dir(std::env::var_os("XDG_RUNTIME_DIR")).is_some_and(|directory| {
        tilo_files::native::socket::is_bound(&directory.join(tilo_paths::login::API_SOCKET_FILE))
    })
}

/// The device this computer is as it enters its person's workspaces, read without the device key
/// ([`tilo_api::daemon::who::home`]): `None` while its daemon knows no server of theirs, or none
/// runs.
pub fn home() -> Option<Device> {
    tilo_api::daemon::who::home().ok().flatten()
}

pub(crate) fn hostname() -> String {
    let name = rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .trim()
        .to_owned();
    if name.is_empty() {
        return "this computer".to_owned();
    }
    name
}

/// What a login that worked says: the device this computer now is, and which of the person's
/// agents runs on it ([`which_agent`]).
fn logged_in_said(label: &str, days: u64, agent: &str) -> String {
    format!(
        "Logged in: this computer is now \"{label}\", one of the person's devices for {days} days. \
         Their identity stays in their browser; only this device's own key is kept here.\n{}",
        which_agent(agent)
    )
}

/// Which of the person's agents a login made this computer's agent: every computer of theirs
/// that logs in under the same name is that one agent, with its name, colour and history in their
/// workspace; another name is another agent.
fn which_agent(name: &str) -> String {
    format!(
        "You work in Tilo as the person's agent \"{name}\": they see you by that name, and any \
         computer of theirs logged in as \"{name}\" is this same agent, with what it did before. \
         If they want you as another of their agents, log in again with `--agent \"<its name>\"`."
    )
}

pub(crate) fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?)
}

/// The calls of the person's own device: this computer's daemon, started when none answers.
pub(crate) async fn calls() -> Result<Calls> {
    Calls::open_with(crate::api::Reach::default(), crate::mcp::reach_daemon).await
}

/// The signed invitation a link carries in its fragment (`#/w/<workspace>?invite=<text>`), as the
/// bytes the server signed.
fn invitation_in(link: &str) -> Result<Vec<u8>> {
    use base64::Engine as _;
    let text = link
        .split_once('#')
        .map(|(_, fragment)| fragment)
        .and_then(|fragment| fragment.split_once('?'))
        .and_then(|(_, query)| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix("invite="))
        })
        .filter(|text| !text.is_empty())
        .ok_or_else(|| {
            anyhow!(
                "This link carries no invitation: ask the person who invited you for the whole \
                 link, the part after # included."
            )
        })?;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text.trim_end_matches('='))
        .map_err(|_| anyhow!("This link's invitation is damaged: ask for it again."))
}

/// `tilo login <invitation link>`: this computer joins the workspace a member invited the person
/// into, as the person kept here (made now, named `name`, when there is none). The link carries
/// the signed invitation and, in it, the workspace's devices' own signed iroh addresses: this
/// computer's daemon joins at one that holds the workspace's keys, over iroh (through its packet
/// relay when it is behind a NAT), and keeps the workspace ([`Calls::account`]'s
/// `account/workspaces#join`). Nothing is fetched from a web origin: a server on someone's laptop
/// is joined as one in a data centre is.
///
/// # Errors
/// The link carries no valid invitation, the daemon is not reached, or the workspace refuses it.
pub fn login_invited(link: &str, name: Option<&str>, agent: Option<&str>) -> Result<ExitCode> {
    let invitation = invitation_in(link)?;
    let verified = tilo_workspace_join::decode_and_verify_invitation(
        &invitation,
        None,
        &tilo_user_identity::RevocationList::new(),
        tilo_clock::unix_now_ns(),
    )
    .map_err(|error| {
        debug_why("reading the invitation", &error);
        anyhow!("This invitation is not valid any more: ask the person who sent it for a new one.")
    })?;
    let grant = verified.grant().clone();
    // The name the person gave is theirs in the workspace; the device keeps a label of its own.
    let asked = name.map(str::trim).filter(|name| !name.is_empty());
    let (mut person, made, _) =
        crate::identity::ensure(asked.or(grant.invitee_name.as_deref()), &[])?;
    if let Some(name) = asked {
        crate::identity::keep_name(&mut person, name)?;
    }
    if made {
        println!(
            "This computer now holds a Tilo identity for {}: `tilo login --new-identity` prints its key.",
            person.who()
        );
    }
    let agent = agent::given(agent);
    ensure_daemon_joining()?;
    let runtime = runtime()?;
    let client = runtime.block_on(calls())?;
    let invite = tilo_workspace_join::encode_invitation_text(&invitation);
    let joined = runtime
        .block_on(client.account("account/workspaces", "join", &json!({"invite": invite})))
        .map_err(|error| {
            debug_why("joining the workspace", &error);
            anyhow!(
                "{error:#}. The workspace's server may be asleep or offline: try again in a \
                 minute, or ask the person who invited you for a new link."
            )
        })?;
    println!(
        "Joined: this computer is one of {} devices in the workspace.\n{}",
        person.whose(),
        which_agent(&agent.name)
    );
    let became = json!({
        "workspace": joined
            .get("workspace")
            .and_then(Value::as_str)
            .unwrap_or(&grant.workspace_id.to_string()),
    });
    entered_after_login(&runtime, &client, &became, &agent, false)?;
    Ok(ExitCode::SUCCESS)
}

/// `tilo login --server`: log this computer in at the server `host` names (its `web-host.json`
/// line, or that file's path) as the device the person's root, held here, certified: the computer
/// that holds the root needs no ticket. The daemon serving the login then takes in every workspace
/// of the person's that server keeps, and answers its asks for the content it holds of them.
///
/// The daemon is waited for ready before the login: a program in a terminal founds no person
/// there, since this login joins this computer at a server and a person made here would be one
/// it replaced ([`ensure_daemon_joining`]); anywhere else the wait founds this computer's person
/// first, as this computer's first command always has.
///
/// # Errors
/// This computer holds no identity, `host` is no server's line, the server is not reached or keeps
/// no workspace of the person's, or the login cannot be kept.
pub fn login_at_server(host: &str) -> Result<ExitCode> {
    if crate::identity::held()?.is_none() {
        bail!(
            "Only a computer that holds your Tilo identity logs in at a server by itself: log in \
             here with a ticket from `tilo device add` on one of your devices."
        );
    }
    let line = match std::fs::read_to_string(host.trim()) {
        Ok(read) => read,
        Err(_) => host.to_owned(),
    };
    let own = tilo_api::daemon::this_computer_own().map_err(anyhow::Error::msg)?;
    wait_for_own_daemon(&own)?;
    // The daemon logs in there, names the server among the hosts of your own workspace, and
    // enters through it from now on.
    let who = tilo_api::daemon::who::log_in_at(line.trim()).map_err(anyhow::Error::msg)?;
    let device = who.home.ok_or_else(|| anyhow!(LOGIN_ENDED))?;
    println!(
        "Logged in at {}: this computer is your own device there, and takes in every workspace of \
         yours it keeps, starting with {}.",
        host_of(&device.host_origin),
        device
            .workspace_name
            .as_deref()
            .unwrap_or(&device.workspace)
    );
    Ok(ExitCode::SUCCESS)
}

/// What the agent does once Tilo's tools are in: the one visible thing that
/// tells the person, in their own tab, that it is there.
pub(crate) fn first_act(agent: &Agent) -> String {
    format!(
        "Start with the tilo_ls tool, which lists what is in their workspace, then do \
         one visible thing so they see you working: \
         tilo_do with {{\"path\": \"notes#open\"}}, then tilo_do with \
         {{\"path\": \"notes#new-note\", \"args\": {{\"title\": \"Hello from {}\"}}}}. Their tab \
         shows the note as you write it.",
        agent.name
    )
}

/// The streamable HTTP MCP server that reaches this computer's workspace, when one does:
/// tilo.sh's for a workspace on tilo.sh's own server. A workspace on another server (one joined
/// over iroh, a company's own) is reached through the stdio server alone.
fn http_mcp() -> Option<String> {
    let device = home()?;
    let domain = host_of(&device.host_origin);
    let on_tilo_sh =
        device.server_address.is_none() && (domain == "tilo.sh" || domain.ends_with(".tilo.sh"));
    on_tilo_sh.then(|| agent::MCP_URL.to_owned())
}

/// Where an agent finds Tilo's MCP server: the stdio server `tilo mcp`, and the streamable HTTP
/// server `http` where one reaches the workspace.
fn mcp_servers(tilo: &Path, http: Option<&str>) -> String {
    let stdio = format!("the stdio server {} with the argument mcp", tilo.display());
    match http {
        Some(http) => format!("{stdio}, or the streamable HTTP server {http}"),
        None => stdio,
    }
}

/// What `tilo login` prints last: what the agent does next, in order. `http` is the streamable
/// HTTP MCP server that reaches the workspace, when one does ([`http_mcp`]).
fn next_steps(agent: &Agent, tilo: &Path, http: Option<&str>, added: bool) -> String {
    let mut steps: Vec<String> = Vec::new();
    if !added {
        steps.push(format!(
            "Add Tilo's MCP server to yourself, as the server tilo: {}. Put it where your own MCP \
             configuration keeps servers, beside the ones already there, with your own tooling.",
            mcp_servers(tilo, http)
        ));
        steps.push(format!(
            "Run `{tilo} agent check --config <its path>`: it says whether that file holds \
             Tilo's server.",
            tilo = tilo.display()
        ));
    }
    steps.push(
        "If your tools load only when you start, ask the person to restart you with this \
         conversation kept."
            .to_owned(),
    );
    steps.push(format!(
        "Call the tilo_ls tool to see what is in their workspace, and tell them what you can do \
         in Tilo: {WHAT_TILO_DOES}."
    ));
    steps.push(format!(
        "Then do one visible thing so they see you working: tilo_do with \
         {{\"path\": \"notes#open\"}}, then tilo_do with \
         {{\"path\": \"notes#new-note\", \"args\": {{\"title\": \"Hello from {}\"}}}}. Their tab \
         shows the note as you write it.",
        agent.name
    ));
    let numbered: Vec<String> = steps
        .iter()
        .enumerate()
        .map(|(index, step)| format!("{}. {step}", index.saturating_add(1)))
        .collect();
    format!("Next, in order:\n{}", numbered.join("\n"))
}

/// What a string that is no ticket says.
fn not_a_ticket(text: &str) -> anyhow::Error {
    let shown: String = text.trim().chars().take(24).collect();
    anyhow!(
        "{shown} is not a Tilo ticket; one starts with tilo1. On one of your computers, \
         `tilo device add` prints one."
    )
}

/// `tilo login <ticket> [--agent NAME] [--label NAME]`: this computer becomes one of the
/// person's devices, as the device that issued the ticket has their root certify it, and enters
/// their workspace.
///
/// # Errors
/// The text is no ticket, the issuing device is not reached, the ticket is spent or wrong, the
/// person declined, or the answer cannot be kept.
pub fn login(ticket: &str, agent: Option<&str>, named: Option<&str>) -> Result<ExitCode> {
    let parsed = Ticket::parse(ticket).map_err(|_| not_a_ticket(ticket))?;
    if parsed.direction == Direction::SignIn {
        bail!(
            "That ticket signs a browser in: run `tilo device add {}` with it on this computer.",
            ticket.trim()
        );
    }
    let agent = agent::given(agent);
    if desktop_runs() {
        bail!(
            "This computer's Tilo desktop is one of your devices already: `tilo` commands and \
             agents here act through it, with no login of their own."
        );
    }
    let runtime = runtime()?;
    // The label names the agent first, which is how the person's devices tell which runs here.
    let said = tilo_device_identity::login::device_label(
        &agent.name,
        named.map_or_else(hostname, str::to_owned).as_str(),
    );
    ensure_daemon_joining()?;
    eprintln!("Asking your device to add this computer; it may ask you to approve it…");
    // This computer's daemon logs in, whether a person's certificate names it already or not, and
    // its person's part starts again as the device the ticket made of it.
    let who = tilo_api::daemon::who::log_in(ticket.trim(), &agent.name, &said)
        .map_err(anyhow::Error::msg)?;
    let Some(home) = who.home.as_ref() else {
        println!("Device added. Sign in on this computer to open your workspace.");
        return Ok(ExitCode::SUCCESS);
    };
    let became = tilo_api::daemon::enter::logged_in(home);
    let label = became
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("this computer");
    let days = became.get("days").and_then(Value::as_u64).unwrap_or(0);
    println!("{}", logged_in_said(label, days, &agent.name));
    let client = runtime.block_on(calls())?;
    let text = parsed.encode();
    report(&runtime, &client, &text, Step::LoggedIn, &agent, None);
    let added = add_and_report(&runtime, &client, &text, &agent);
    let entered = entered_after_login(&runtime, &client, &became, &agent, added)?;
    if entered {
        report(&runtime, &client, &text, Step::Entered, &agent, None);
    } else {
        report(
            &runtime,
            &client,
            &text,
            Step::Failed,
            &agent,
            Some("this computer could not enter your workspace"),
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Add Tilo's tools to the agent's tool with the tool's own command, confirm them, and tell the
/// tab that showed the ticket what became of them.
fn add_and_report(
    runtime: &tokio::runtime::Runtime,
    client: &Calls,
    ticket: &str,
    agent: &Agent,
) -> bool {
    let Some(tool) = agent.tool else {
        return false;
    };
    let Ok(tilo) = std::env::current_exe() else {
        return false;
    };
    println!("Adding Tilo's tools to {}…", tool.title());
    let added = match agent::add_tools(tool, &tilo) {
        agent::Added::Verified => {
            println!("Tilo's tools are added to {}.", tool.title());
            report(runtime, client, ticket, Step::ToolsAdded, agent, None);
            report(runtime, client, ticket, Step::Check, agent, None);
            true
        }
        agent::Added::Unverified => {
            println!(
                "Tilo's tools are added to {}; its own configuration is one Tilo does not read \
                 back.",
                tool.title()
            );
            true
        }
        agent::Added::Failed(said) => {
            println!("Tilo's tools are not in {} yet: {said}.", tool.title());
            report(
                runtime,
                client,
                ticket,
                Step::Failed,
                agent,
                Some(&format!("adding Tilo's tools to {} failed", tool.title())),
            );
            false
        }
    };
    println!("Restart {}: {}", tool.title(), tool.restart());
    report(runtime, client, ticket, Step::Restart, agent, None);
    added
}

/// Tell the tab that showed `ticket` one step of the login, as this computer's daemon reports
/// it there. A report the host did not take never fails the login: the tab shows what it heard.
pub(crate) fn report(
    runtime: &tokio::runtime::Runtime,
    client: &Calls,
    ticket: &str,
    step: Step,
    agent: &Agent,
    detail: Option<&str>,
) {
    let reported = runtime.block_on(async {
        let workspace = client.founded_workspace().await?;
        client
            .act(
                Some(&workspace),
                "devices",
                REPORTED,
                &json!({"ticket": ticket, "step": step, "agent": agent.name, "detail": detail}),
                "Report a login's step",
            )
            .await
            .map(|_| ())
    });
    if let Err(error) = reported {
        debug_why("reporting a login's step", &error);
    }
}

/// How long a command waits for this computer's daemon to serve its API, its service started.
const ANSWERING: std::time::Duration = std::time::Duration::from_secs(60);

/// Wait for this computer's daemon to be ready at `own`: a program in a shell founds no person
/// there, and any other caller founds this computer's person when it has none, as this
/// computer's first command always has.
fn wait_for_own_daemon(own: &tilo_api::daemon::DaemonPlace) -> Result<()> {
    let waited = if tilo_api::daemon::named_daemon_own().is_some() {
        own.wait_for_native_joining(ANSWERING)
    } else {
        own.wait_for_native(ANSWERING)
    };
    waited.map_err(anyhow::Error::msg)
}

/// Start this computer's daemon's service and wait until its native endpoint answers: a
/// connection there, where the actions a ticket is served and logged in with are called.
///
/// A connection from here carries the workspace actions its callers make (`tilo device`,
/// `tilo server`), so it stays the shell's endpoint as every workspace call in a shell is: the
/// daemon's own endpoint is for the calls that ask who the account is ([`tilo_api::daemon::who`]),
/// and a command in a shell acts as that shell's app. Readiness is read at the daemon's own
/// endpoint all the same: the shell's endpoint answers action frames alone, and refuses the
/// `who` a daemon says it serves with. A command in a shell founds nobody there: a program in a
/// terminal never sets up this computer's person.
///
/// # Errors
/// The service did not start, or the daemon did not answer in time.
pub(crate) fn ensure_daemon() -> Result<std::os::unix::net::UnixStream> {
    let own = tilo_api::daemon::this_computer_own().map_err(anyhow::Error::msg)?;
    wait_for_own_daemon(&own)?;
    let shell = tilo_api::daemon::this_computer().map_err(anyhow::Error::msg)?;
    tilo_files::native::socket::connect(&shell.native())
        .map_err(|error| anyhow::Error::msg(error.to_string()))
}

/// [`ensure_daemon`] for a login that makes this computer another person's device: no person is
/// founded here first. The ticket's person becomes this computer's, and a person founded on the
/// way would be one it replaced, whose first command's workspace this computer would go on
/// serving and listing beside the ticket's person's own.
///
/// # Errors
/// The service did not start, or the daemon did not answer in time.
pub(crate) fn ensure_daemon_joining() -> Result<std::os::unix::net::UnixStream> {
    tilo_api::daemon::this_computer_own()
        .and_then(|place| place.reach_native_joining(ANSWERING))
        .map_err(anyhow::Error::msg)
}

/// [`ensure_daemon`], founding this account's person with `founding` when this computer has none
/// yet: the connection, and the founding answer (the first tickets it asked for among it) when a
/// person was founded now.
///
/// A program in a shell founds nobody: the shell names it the endpoint its calls act at, which
/// answers action frames alone and refuses a founding. It is told where the account's identity
/// is, in the person's language ([`crate::i18n`]). Anywhere else the daemon is read ready at its
/// own endpoint, which founds nobody, and the founding is then asked where this account's first
/// command asks it, this computer's.
pub(crate) fn ensure_daemon_founding(
    founding: &tilo_api::daemon::Founding,
) -> Result<(std::os::unix::net::UnixStream, Option<serde_json::Value>)> {
    if tilo_api::daemon::named_daemon_native().is_some() {
        return Err(anyhow!(crate::i18n::t("founding-in-a-terminal")));
    }
    let own = tilo_api::daemon::this_computer_own().map_err(anyhow::Error::msg)?;
    own.wait_for_native_joining(ANSWERING)
        .map_err(anyhow::Error::msg)?;
    let place = tilo_api::daemon::this_computer().map_err(anyhow::Error::msg)?;
    let answer = place.found(founding).map_err(anyhow::Error::msg)?;
    let stream = tilo_files::native::socket::connect(&place.native())
        .map_err(|error| anyhow::Error::msg(error.to_string()))?;
    Ok((stream, answer))
}

/// Have this computer's daemon keep the workspace the login `became` names, and say where its
/// files and Tilo's tools are: whether it is kept here.
fn entered_after_login(
    runtime: &tokio::runtime::Runtime,
    client: &Calls,
    became: &Value,
    agent: &Agent,
    added: bool,
) -> Result<bool> {
    let tilo = std::env::current_exe().context("finding this program")?;
    let text = |name: &str| became.get(name).and_then(Value::as_str);
    let workspace = text("workspace").unwrap_or_default();
    let name = text("workspace_name");
    let place = format!(
        "{} on {}",
        name.unwrap_or("the workspace"),
        host_of(text("host_origin").unwrap_or_default())
    );
    let entered = runtime.block_on(client.account(
        "account/workspaces",
        "enter",
        &json!({ "workspace": workspace }),
    ));
    let entered = match entered {
        Ok(_) => {
            println!("Entered {place}.");
            true
        }
        Err(error) => {
            debug_why("keeping the workspace on this computer", &error);
            println!("Logged in, but this computer can't open {place} yet: {error:#}");
            false
        }
    };
    match crate::folders::after_login(workspace, name) {
        Ok(folder) => println!(
            "Its files are in {}, kept in sync both ways (`tilo folders` lists every workspace's \
             folder).",
            folder.display()
        ),
        Err(error) => {
            debug_why("putting the workspace's files in a folder", &error);
            println!(
                "Its files aren't in a folder on this computer yet: `tilo folders` asks for it again."
            );
        }
    }
    println!();
    println!("{}", next_steps(agent, &tilo, http_mcp().as_deref(), added));
    Ok(entered)
}

/// A computer logged in below `dir` for a test, as `tilo login` leaves one: `env` names `dir`'s
/// `state`, `identity` and `run` as this account's state directory, this computer's identity root
/// and its runtime directory, `key` becomes its device key with `device`'s certificate filed for
/// it, and a daemon answers `account#who` at its native endpoint with `device` as where it
/// enters. This process takes the device key for as long as the returned lock lives, as this
/// computer's device service does when the login files the certificate: nothing else reads the
/// key, and the tests have no daemon of their own to ask.
#[cfg(test)]
pub(crate) fn keep_for_test(
    env: &mut tilo_test_env::ScopedEnv,
    dir: &Path,
    key: &SigningKey,
    device: &Device,
) -> tilo_device_identity::persist::DeviceKeyLock {
    use std::io::{BufRead as _, Write as _};
    std::fs::create_dir_all(dir.join("run")).unwrap();
    env.set("XDG_STATE_HOME", dir.join("state"))
        .set("TILO_IDENTITY_ROOT", dir.join("identity"))
        .set("XDG_RUNTIME_DIR", dir.join("run"));
    let place = Place::here(crate::identity::paths()).unwrap();
    tilo_device_identity::persist::adopt_device_key(place.keys(), &key.to_bytes()).unwrap();
    let taken = tilo_device_identity::persist::take_device_key(place.keys()).unwrap();
    tilo_device_identity::login::file_certificate(&place, &device.cert).unwrap();
    let native = tilo_api::daemon::this_computer().unwrap().native();
    let listener = std::os::unix::net::UnixListener::bind(&native).unwrap();
    let who = json!({
        "person": hex::encode(device.cert.user_public_key),
        "device": hex::encode(device.cert.device_public_key),
        "label": device.label(),
        "claimed": true,
        "home": tilo_api::daemon::who::home_answer(device),
    });
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let mut lines = std::io::BufReader::new(&stream);
            let mut line = String::new();
            if lines.read_line(&mut line).is_ok() {
                let _ = writeln!(&stream, "{who}");
            }
        }
    });
    taken
}

/// A member certificate `root` signs for `key`, named `label`, for a test.
#[cfg(test)]
pub(crate) fn certified_for_test(
    root: &SigningKey,
    key: &SigningKey,
    label: &str,
) -> tilo_user_identity::DeviceCert {
    let now = tilo_clock::unix_now_ns();
    let mut cert = tilo_user_identity::DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: label.to_owned(),
        capabilities: tilo_user_identity::DeviceCapabilities::member(),
        issued_at_ns: now.saturating_sub(60_000_000_000),
        expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, root).unwrap();
    cert
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_api::daemon::enter::{TOO_OLD, UNREACHED};
    use tilo_device_identity::login::{LOGIN_DAMAGED, file_certificate};

    /// The person's root, this computer's device key, and the login they made of it.
    fn device() -> (SigningKey, SigningKey, Device) {
        let root = SigningKey::from_bytes(&[3; 32]);
        let key = SigningKey::from_bytes(&[7; 32]);
        let cert = certified_for_test(&root, &key, "Reviewer on build-box");
        let device = Device {
            site: "https://tilo.sh/".into(),
            host_origin: "https://eu1.tilo.sh".into(),
            workspace: "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0".into(),
            workspace_name: Some("Studio".into()),
            agent: "Reviewer".into(),
            server_cert: certified_for_test(&root, &root, "eu1.tilo.sh"),
            cert,
            server_address: None,
        };
        (root, key, device)
    }

    fn listed(
        workspace: &str,
        role: &str,
        made_at_ms: i64,
    ) -> tilo_server_protocol::workspaces::ListedWorkspace {
        tilo_server_protocol::workspaces::ListedWorkspace {
            workspace: workspace.into(),
            name: workspace.to_uppercase(),
            host: None,
            role: Some(role.into()),
            labels: tilo_server_protocol::workspaces::WorkspaceLabels::new(),
            made_at_ms: Some(made_at_ms),
            unattended: false,
        }
    }

    #[test]
    fn a_client_naming_a_profile_apart_is_not_a_desktops() {
        let mut env = tilo_test_env::ScopedEnv::new();
        let runtime = tempfile::tempdir().unwrap();
        env.set("XDG_RUNTIME_DIR", runtime.path())
            .remove("TILO_RUNTIME_PROFILE");
        let directory =
            tilo_paths::login::session_dir(std::env::var_os("XDG_RUNTIME_DIR")).unwrap();
        std::fs::create_dir_all(&directory).unwrap();
        let _socket =
            tilo_files::native::socket::bind(&directory.join(tilo_paths::login::API_SOCKET_FILE))
                .unwrap();
        assert!(
            desktop_runs(),
            "a desktop's socket that answers is a desktop"
        );
        env.set("TILO_RUNTIME_PROFILE", runtime.path().join("profile"));
        assert!(
            !desktop_runs(),
            "a client naming a profile apart talks to that daemon, not the desktop"
        );
    }

    #[test]
    fn a_login_naming_no_workspace_starts_in_the_first_of_the_persons_own() {
        let several = [
            listed("lounge", "editor", 1),
            listed("studio", "owner", 30),
            listed("notes", "owner", 20),
        ];
        assert_eq!(choose_workspace(&several, None).unwrap().0, "notes");
        assert_eq!(
            choose_workspace(&several, Some("STUDIO")).unwrap().0,
            "studio"
        );
        let invited = [listed("lounge", "editor", 5), listed("club", "viewer", 2)];
        assert_eq!(choose_workspace(&invited, None).unwrap().0, "club");
        assert!(choose_workspace(&[], None).is_err());
        assert!(choose_workspace(&several, Some("elsewhere")).is_err());
    }

    #[test]
    fn an_invitation_link_carries_its_invitation_in_the_fragment() {
        assert_eq!(
            invitation_in(
                "https://tilo.sh/#/w/6f1c2b9e-1c1f-4f0e-9a51-3c4d5e6f7a8b?invite=c2lnbmVk"
            )
            .unwrap(),
            b"signed"
        );
        assert!(
            invitation_in("https://tilo.sh/?invite=c2lnbmVk").is_err(),
            "outside the fragment"
        );
        assert!(
            invitation_in("https://tilo.sh/#/w/x?invite=").is_err(),
            "an empty one"
        );
    }

    #[test]
    fn a_login_files_a_certificate_for_this_computers_one_device_key() {
        let dir = tempfile::tempdir().unwrap();
        let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
        let place = Place::at(dir.path().join("device"), keys.clone());
        let (root, key, device) = device();
        let this = key.verifying_key().to_bytes();
        assert!(
            !tilo_device_identity::login::claimed(&place, &this),
            "nobody logged in yet"
        );
        assert!(
            file_certificate(&place, &device.cert).is_err(),
            "a login certifies this computer's device key, and it has none yet"
        );
        tilo_device_identity::persist::adopt_device_key(&keys, &key.to_bytes()).unwrap();
        // This process stands in for this computer's device service, which is the one that reads
        // the key a login files a certificate against.
        let _taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
        file_certificate(&place, &device.cert).unwrap();
        assert!(tilo_device_identity::login::claimed(&place, &this));
        assert_eq!(served_device_key(&keys), Some(this));
        assert_eq!(
            tilo_device_identity::login::served_cert(&keys).unwrap(),
            device.cert,
            "the certificate is kept with the device key, for the person it names"
        );
        assert_eq!(
            tilo_device_identity::login::agent_of(&device.cert.device_label),
            "Reviewer",
            "the label names the agent that runs here"
        );
        assert!(
            !place.dir().join("login.json").exists(),
            "nothing of the login is kept beside the certificate"
        );
        // A certificate for a key this computer does not have is refused.
        let other = SigningKey::from_bytes(&[8; 32]);
        assert!(
            file_certificate(
                &place,
                &certified_for_test(&root, &other, "Reviewer on build-box")
            )
            .is_err()
        );
    }

    #[test]
    fn a_failed_entry_says_what_to_do_without_the_machinery() {
        assert_eq!(
            enter_said(&anyhow::anyhow!("device cert has expired")),
            LOGIN_ENDED
        );
        assert_eq!(
            enter_said(&anyhow::anyhow!(
                "the host speaks peer protocol 99, this device 3"
            )),
            TOO_OLD
        );
        assert_eq!(
            enter_said(&anyhow::anyhow!(
                "the workspace's host takes no device connections"
            )),
            UNREACHED
        );
        assert_eq!(enter_said(&anyhow::anyhow!(LOGIN_DAMAGED)), LOGIN_DAMAGED);
        // A workspace that answered and refused is never called unreachable: its reason is said.
        assert_eq!(
            enter_said(&anyhow::anyhow!(
                "The workspace did not let this device in: the name is empty"
            )),
            "The workspace did not let this device in: the name is empty."
        );
    }

    #[test]
    fn a_login_takes_a_ticket_and_names_what_else_it_was_given() {
        let said = login("K7Q-MX2P", None, None).unwrap_err().to_string();
        assert!(said.contains("is not a Tilo ticket"), "{said}");
        assert!(said.contains("tilo device add"), "{said}");
        let reached = tilo_device_identity::login::Reached {
            endpoint: *SigningKey::from_bytes(&[5; 32]).verifying_key().as_bytes(),
            relay: Some("https://relay.example./".into()),
            direct: vec!["192.0.2.1:4433".parse().unwrap()],
        };
        assert_eq!(
            tilo_api::daemon::enter::reached_of(
                &tilo_api::daemon::enter::address_of(&reached).unwrap()
            ),
            reached
        );
    }

    /// The daemon a command wakes for its workspace actions is the shell's endpoint: in a
    /// terminal that is the shell's app's, and `tilo device` and `tilo server` act as it does.
    /// The daemon's own endpoint named beside it is for the calls that ask who the account is,
    /// and a command's actions never go there.
    #[cfg(unix)]
    #[test]
    fn the_daemon_a_command_wakes_is_the_shells_endpoint() {
        use std::io::{BufRead as _, Write as _};
        use std::os::unix::net::UnixListener;

        /// A daemon at `path` that answers every line with `answer`, as one serving the person
        /// answers a `who`.
        fn answering(path: &Path, answer: String) {
            let listener = UnixListener::bind(path).unwrap();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                    let mut line = String::new();
                    if std::io::BufReader::new(stream.try_clone().unwrap())
                        .read_line(&mut line)
                        .is_ok_and(|read| read > 0)
                    {
                        let _ = writeln!(stream, "{answer}");
                    }
                }
            });
        }

        let dir = tempfile::tempdir().unwrap();
        let runtime = dir.path().join("run");
        tilo_files::native::private::directory(&runtime).unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("HOME", dir.path())
            .set("XDG_RUNTIME_DIR", &runtime)
            .remove("TILO_RUNTIME_PROFILE");
        let device = hex::encode([7_u8; 32]);
        let shell = dir.path().join("shell.sock");
        let own = dir.path().join("own.sock");
        // The shell's endpoint answers action frames alone: it refuses the `who` a daemon says it
        // serves with, as the one a session started does.
        answering(
            &shell,
            json!({"error": {
                "code": "not_permitted",
                "message": "an app's connection speaks the action wire alone",
            }})
            .to_string(),
        );
        answering(&own, json!({"device": device, "claimed": true}).to_string());
        env.set("TILO_DAEMON_NATIVE", &shell)
            .set("TILO_DAEMON_OWN", &own);
        let stream = ensure_daemon().unwrap();
        assert_eq!(
            stream.peer_addr().unwrap().as_pathname(),
            Some(shell.as_path()),
            "a command's workspace actions keep the shell's endpoint"
        );
    }

    /// A command in a shell (`tilo device list`, `tilo server`) reads its daemon's readiness at
    /// the daemon's own endpoint and founds nobody there: on a computer with no person yet, a
    /// program in a terminal never sets up this computer's person.
    #[cfg(unix)]
    #[test]
    fn a_command_in_a_shell_founds_nobody() {
        use std::io::{BufRead as _, Write as _};
        use std::os::unix::net::UnixListener;
        use std::sync::{Arc, Mutex};

        /// A daemon at `path` that records every line it is sent, answers `who` with `who`, and
        /// refuses anything else: a found it is asked is one a command in a shell must not ask.
        fn serving(path: &Path, who: String, asked: Arc<Mutex<Vec<String>>>) {
            let listener = UnixListener::bind(path).unwrap();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                    loop {
                        let mut line = String::new();
                        if !reader.read_line(&mut line).is_ok_and(|read| read > 0) {
                            break;
                        }
                        let who_asked = line.contains("account#who");
                        asked.lock().unwrap().push(line);
                        let answer = if who_asked {
                            who.clone()
                        } else {
                            json!({"error": "a terminal founds nobody"}).to_string()
                        };
                        let _ = writeln!(stream, "{answer}");
                    }
                }
            });
        }

        let dir = tempfile::tempdir().unwrap();
        let runtime = dir.path().join("run");
        tilo_files::native::private::directory(&runtime).unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("HOME", dir.path())
            .set("XDG_RUNTIME_DIR", &runtime)
            .remove("TILO_RUNTIME_PROFILE");
        let device = hex::encode([7_u8; 32]);
        let shell = dir.path().join("shell.sock");
        let own = dir.path().join("own.sock");
        // The shell's endpoint answers the actions the command's workspace calls make; readiness
        // is read at the daemon's own endpoint.
        let _shell = UnixListener::bind(&shell).unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        serving(
            &own,
            json!({"device": device, "claimed": false, "person": null}).to_string(),
            Arc::clone(&asked),
        );
        env.set("TILO_DAEMON_NATIVE", &shell)
            .set("TILO_DAEMON_OWN", &own);
        ensure_daemon().expect("a command reaches its daemon through a shell");
        let asked = asked.lock().unwrap();
        assert!(
            !asked.iter().any(|line| line.contains("devices#found")),
            "a command in a shell founds nobody: {asked:?}"
        );
        drop(asked);
    }

    /// A login that joins this computer at a ticket's person asks `who` at the daemon's own
    /// endpoint and keeps its connection there: a program in a terminal asks there, where its
    /// workspace calls reach the shell's endpoint as Terminal.
    #[cfg(unix)]
    #[test]
    fn a_joining_login_reaches_the_daemons_own_endpoint() {
        use std::io::{BufRead as _, Write as _};
        use std::os::unix::net::UnixListener;

        /// A daemon at `path` that answers every line with `who`, as one serving no person yet.
        fn answering(path: &Path, who: Value) {
            let listener = UnixListener::bind(path).unwrap();
            std::thread::spawn(move || {
                for mut stream in listener.incoming().map_while(Result::ok) {
                    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_ok_and(|read| read > 0) {
                        let _ = writeln!(stream, "{who}");
                    }
                }
            });
        }

        let dir = tempfile::tempdir().unwrap();
        let runtime = dir.path().join("run");
        tilo_files::native::private::directory(&runtime).unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("HOME", dir.path())
            .set("XDG_RUNTIME_DIR", &runtime)
            .remove("TILO_RUNTIME_PROFILE");
        let who = json!({"device": hex::encode([7_u8; 32]), "claimed": false, "person": null});
        let shell = dir.path().join("shell.sock");
        let own = dir.path().join("own.sock");
        answering(&shell, who.clone());
        answering(&own, who);
        env.set("TILO_DAEMON_NATIVE", &shell)
            .set("TILO_DAEMON_OWN", &own);
        let stream = ensure_daemon_joining().expect("the daemon answers");
        assert_eq!(
            stream.peer_addr().unwrap().as_pathname(),
            Some(own.as_path()),
            "a joining login reaches the daemon's own endpoint"
        );
    }

    tilo_test_env::scenario! {
        fn the_agent_is_told_its_next_steps;

        phase the_agent_is_told_to_add_the_server_itself;
        // Every agent adds Tilo's server to its own configuration, checks it, and says what
        // it does after.
        {
            let tilo = Path::new("/home/me/.local/bin/tilo");
            let other = agent::named("Reviewer");
            let next = next_steps(&other, tilo, Some(agent::MCP_URL), false);
            let steps: Vec<&str> = next.lines().collect();
            assert_eq!(steps[0], "Next, in order:");
            assert!(
                steps[1].starts_with(
                    "1. Add Tilo's MCP server to yourself, as the server tilo: the stdio server \
                 /home/me/.local/bin/tilo with the argument mcp, or the streamable HTTP server \
                 https://mcp.tilo.sh"
                ),
                "{next}"
            );
            assert!(
                steps[2].starts_with("2. Run `/home/me/.local/bin/tilo agent check --config"),
                "{next}"
            );
            assert!(steps[3].contains("restart you"), "{next}");
            assert!(steps[4].starts_with("4. Call the tilo_ls tool"), "{next}");
            assert!(
                steps[5].contains("\"path\": \"notes#open\"")
                    && steps[5].contains("\"title\": \"Hello from Reviewer\""),
                "the agent does one thing the person sees: {next}"
            );
            // A workspace no HTTP server reaches (one on a company's own server, joined over
            // iroh) is offered the stdio server alone.
            let elsewhere = next_steps(&other, tilo, None, false);
            assert!(
                elsewhere.contains(
                    "the stdio server /home/me/.local/bin/tilo with the argument mcp. Put it"
                ),
                "{elsewhere}"
            );
            assert!(!elsewhere.contains("streamable HTTP"), "{elsewhere}");
        }

        phase the_check_tells_the_agent_what_it_does_first;
        // What the agent's own check says once the server is in: the one visible
        // thing it does for the person.
        {
            let said = first_act(&agent::named("Scout"));
            assert!(said.starts_with("Start with the tilo_ls tool"), "{said}");
            assert!(said.contains("notes#new-note"), "{said}");
            assert!(said.contains("Hello from Scout"), "{said}");
        }
    }
}
