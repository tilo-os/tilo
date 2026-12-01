//! Entering the workspace a login names, as this computer's device: what `tilo login` does once
//! it is certified, and what the daemon of this computer does for every agent and command of the
//! login. Both dial the server at the address the login keeps, so the sentences a failure says
//! are the same too.

use std::sync::Arc;

use anyhow::{Result, anyhow};
use ed25519_dalek::SigningKey;
use tilo_device_identity::login::{CertifyAnswer, Device, Entry, LOGIN_DAMAGED, Reached};
use tilo_server_client::CertifyError;
use tilo_server_client::login::{PairingLink, SignIn};
use tilo_session_client::device::Device as Entered;

use crate::server::ServerAddress;

/// What a login no server accepts any more says.
pub const LOGIN_ENDED: &str = "This computer's Tilo login has ended: ask the person to run `tilo device add` \
     on one of their devices and log in with the ticket it prints.";

/// What a tilo that speaks another version than the server says.
pub const TOO_OLD: &str = "This tilo is too old for your workspace: install it again with \
     `curl -fsSL https://tilo.sh | sh`.";

/// What a server that answers nothing usable says.
pub const UNREACHED: &str = "Tilo can't be reached from here right now; try again in a minute.";

/// What a computer with no login says.
pub const NOT_LOGGED_IN: &str = "This computer is not logged in to Tilo. Ask the person to run `tilo device add` on one of their devices and give you the ticket it prints; then run tilo login with it, like: tilo login tilo1…";

/// What a logged-in device says of its workspaces' folders while its person's workspace names
/// no server of theirs: it is one of their devices and keeps the workspaces it hosts, and no
/// server lists any for it to keep a folder of.
pub const NO_SERVER_NAMED: &str = "This computer is logged in to Tilo as one of the person's \
     devices. Their workspace names no server of theirs, so no server lists workspaces whose \
     folders it keeps here; the workspaces this computer hosts answer `tilo -w <workspace> ls`.";

/// What a device of the person's says while it reaches none of their servers, which a browser's
/// sign-in and the steps of a computer's login are answered through: it is logged in, and waits.
pub const NO_SERVER_YET: &str = "This computer is one of the person's devices, but it reaches none \
     of their servers yet, and a browser's sign-in is approved through one. `tilo status` says what \
     it waits for; once it is in sync with a server, run this again.";

/// What a device its person's root confined to one workspace (that workspace's VM) says when asked
/// to open a session of its own: it has no copy of the workspace to open one on, and reaches it
/// through the workspace's host, whose session shows who is there.
pub const CONFINED_OPENS_NO_SESSION: &str = "This computer is one workspace's VM: it reaches that \
     workspace through the workspace's host and opens no session of its own. Open the workspace \
     from one of your own devices to see who is in it.";

/// What a device joined over iroh keeps where a web origin would be: the server's endpoint id
/// after it, since such a server has no origin.
pub const IROH_ONLY: &str = "iroh:";

/// Why something failed, for whoever runs the logs: `RUST_LOG` set says
/// this computer keeps them, and the person gets the plain sentence instead.
pub fn debug_why(what: &str, why: &dyn std::fmt::Display) {
    if std::env::var_os("RUST_LOG").is_some() {
        eprintln!("tilo: {what}: {why}");
    }
}

/// Why a device did not enter a workspace, read from the error's own chain: what each surface
/// words for the person, in its own language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotEntered {
    /// The device is one workspace's VM and opens no session of its own.
    Confined,
    /// Its login ended: expired or revoked.
    LoginEnded,
    /// Its login's certificate does not read.
    LoginDamaged,
    /// It speaks an older protocol than the workspace's host.
    TooOld,
    /// The workspace answered and refused it, saying why.
    Refused(String),
    /// The workspace answered and refused it.
    NotLetIn,
    /// Nothing usable answered.
    Unreached,
}

/// Why entering failed, from the error's own chain.
#[must_use]
pub fn not_entered(error: &anyhow::Error) -> NotEntered {
    let chain = format!("{error:#}");
    let says = |needle: &str| chain.contains(needle);
    if says(CONFINED_OPENS_NO_SESSION) {
        NotEntered::Confined
    } else if says("Tilo login has ended") || says("device cert has expired") || says("revoked") {
        NotEntered::LoginEnded
    } else if says("certificate is damaged")
        || says("not hex")
        || says("names no person")
        || says("postcard")
    {
        NotEntered::LoginDamaged
    } else if says("peer protocol")
        || says("handshake frame does not decode")
        || says("malformed answer")
        || says("answers in a way this device does not read")
    {
        NotEntered::TooOld
    } else if let Some((_, reason)) = chain.split_once("The workspace did not let this device in") {
        NotEntered::Refused(reason.trim_end_matches('.').to_owned())
    } else if says("did not let this key in") || says("did not let this computer in") {
        NotEntered::NotLetIn
    } else {
        NotEntered::Unreached
    }
}

/// What a failure to enter the workspace says, from the error's own chain.
#[must_use]
pub fn enter_said(error: &anyhow::Error) -> String {
    match not_entered(error) {
        NotEntered::Confined => CONFINED_OPENS_NO_SESSION.to_owned(),
        NotEntered::LoginEnded => LOGIN_ENDED.to_owned(),
        NotEntered::LoginDamaged => LOGIN_DAMAGED.to_owned(),
        NotEntered::TooOld => TOO_OLD.to_owned(),
        // The workspace answered and said why: that reason is what the person can act on, and
        // calling it unreachable would send them to check a connection that works.
        NotEntered::Refused(reason) => format!("The workspace did not let this device in{reason}."),
        NotEntered::NotLetIn => "Tilo didn't let this computer into the workspace. Ask the person \
                                 to allow it in their Tilo tab, then try again."
            .to_owned(),
        NotEntered::Unreached => UNREACHED.to_owned(),
    }
}

/// Enter the workspace `device` names, as that device, dialing its server at the address the
/// login keeps; its session runs on what the device's own service `lent` it where it runs one.
///
/// A device its person's root confined to one workspace opens no session on what its service
/// lends: that service keeps no copy of the workspace, so the link the session would read through
/// never comes. It is refused at once ([`CONFINED_OPENS_NO_SESSION`]).
///
/// # Errors
/// The login names no server address, or the server is not reached or does not let this device
/// in, or the device is confined to one workspace and is lent its service.
pub async fn connect(
    key: &SigningKey,
    device: &Device,
    lent: Option<tilo_session_client::Lent>,
) -> Result<Entered> {
    connect_signed(Arc::new(key.clone()), device, lent).await
}

/// [`connect`] for a program that signs as the device through its daemon: `signer` answers the
/// handshake's signatures, and the key stays where the daemon keeps it.
///
/// # Errors
/// As [`connect`].
pub async fn connect_signed(
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    device: &Device,
    lent: Option<tilo_session_client::Lent>,
) -> Result<Entered> {
    if lent.is_some() && device.cert.capabilities.workspace_name().is_some() {
        return Err(anyhow!(CONFINED_OPENS_NO_SESSION));
    }
    let address = device
        .server_address
        .as_ref()
        .ok_or_else(|| anyhow!(LOGIN_ENDED))?;
    let sign_in = signed_over_iroh(device, address)?;
    let own = tilo_server_protocol::servers::person_workspace_id(&device.cert.user_public_key);
    let mut entering = Entering {
        sign_in,
        signer,
        lent,
    };
    let entered = enter_trying(&mut entering, &own, ENTERED_WITHIN).await?;
    Ok(entered)
}

/// How long entering the person's own workspace keeps trying sessions a host did not answer on:
/// the wait a host's own entry allows a device, so a login waits no longer than that entry would.
const ENTERED_WITHIN: std::time::Duration = tilo_server_protocol::entering::ENTERING_DEADLINE;

/// How long the enter waits before opening the next session, doubling to the longest pause.
const FIRST_PAUSE: std::time::Duration = std::time::Duration::from_millis(250);
const LONGEST_PAUSE: std::time::Duration = std::time::Duration::from_secs(2);

/// Enter the person's own workspace `own` on a session of `sessions`, trying the next session
/// while a host does not answer and `within` has not passed.
///
/// At the device the login enters through — the device the ticket named, which keeps it when the
/// person's root issued the ticket there, or the server its login enters through — the person is
/// the workspace's one member, so it admits this device as theirs and their list of workspaces,
/// kept there, reaches this device. A session that ends before the host answers, or a host that
/// answers nothing in time, is why the next one is tried: an entry the ended session made stays
/// with the device's own service, and that service holding `own` as a member
/// ([`Sessions::member`]) is the enter done. What the host refused is said in the log and the
/// session it said it on is answered as it is: another session hears the same refusal.
///
/// The join is taken here, before the caller closes its session: a join left to a task of the
/// caller's would die with the session it runs on, and the person's own workspace would never be
/// entered.
async fn enter_trying<S: Sessions>(
    sessions: &mut S,
    own: &str,
    within: std::time::Duration,
) -> Result<S::Session, CertifyError> {
    let started = tokio::time::Instant::now();
    let mut session = sessions.open().await?;
    let mut pause = FIRST_PAUSE;
    loop {
        if sessions.member(own) {
            return Ok(session);
        }
        match sessions.join(&session, own).await {
            Ok(()) => return Ok(session),
            Err(CertifyError::Unanswered) if started.elapsed() < within => {
                tracing::info!(workspace = %own, "the person's own workspace is not entered on this session: trying the next one");
                tokio::time::sleep(pause).await;
                pause = pause.saturating_mul(2).min(LONGEST_PAUSE);
                session = sessions.open().await?;
            }
            Err(error) => {
                tracing::warn!(%error, workspace = %own, "the person's own workspace was not entered at the device the login enters through");
                return Ok(session);
            }
        }
    }
}

/// What entering the person's own workspace asks of the sessions of the device it enters as.
trait Sessions {
    /// One session of the device's.
    type Session;

    /// Open the next session of the device.
    async fn open(&mut self) -> Result<Self::Session, CertifyError>;

    /// Take the person's own workspace `own` in on `session`. A session already in it asks
    /// nothing.
    async fn join(&mut self, session: &Self::Session, own: &str) -> Result<(), CertifyError>;

    /// Whether this device holds `own` as a member through its own service already: what an
    /// entry made on a session that ended still left here.
    fn member(&self, own: &str) -> bool;
}

/// The sessions of the device a login enters as: opened at the server the login names, taking the
/// person's own workspace in through what the device's own service lent.
struct Entering {
    sign_in: SignIn,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    lent: Option<tilo_session_client::Lent>,
}

impl Sessions for Entering {
    type Session = Entered;

    async fn open(&mut self) -> Result<Entered, CertifyError> {
        Entered::enter_lent(
            None,
            &self.sign_in,
            Arc::clone(&self.signer),
            self.lent.clone(),
        )
        .await
    }

    async fn join(&mut self, entered: &Entered, own: &str) -> Result<(), CertifyError> {
        // The login entered the person's own workspace itself: nothing is left to join.
        if own == entered.workspace_id().to_string() {
            return Ok(());
        }
        entered.join(own).await.map(drop)
    }

    fn member(&self, own: &str) -> bool {
        let Some(lent) = self.lent.as_ref() else {
            return false;
        };
        tilo_server_protocol::WorkspaceId::parse(own)
            .is_some_and(|own| lent.links.link(own).is_some())
    }
}

/// Where the server `device` reaches is dialed: at the address its login names.
///
/// # Errors
/// The login names no server address.
#[expect(
    clippy::unused_async,
    reason = "the session's callers await it; it asks nothing of the network since a login names its server's address"
)]
pub async fn server_of(device: &Device) -> Result<tilo_server_client::ServerAddress> {
    device
        .server_address
        .as_ref()
        .map(tilo_server_client::ServerAddress::published)
        .ok_or_else(|| anyhow!(LOGIN_ENDED))
}

/// `device` signed in at the server dialed over iroh at `address`.
///
/// # Errors
/// The login names no workspace a server reads.
pub fn signed_over_iroh(device: &Device, address: &ServerAddress) -> Result<SignIn> {
    Ok(SignIn {
        link: PairingLink {
            site: device.site.clone(),
            host_origin: device.host_origin.clone(),
            workspace: uuid::Uuid::parse_str(&device.workspace)
                .map_err(|_| anyhow!(LOGIN_ENDED))?,
            user_public_key: device.cert.user_public_key,
            invite: None,
        },
        agent: device.agent.clone(),
        label: device.label().to_owned(),
        server: tilo_server_client::ServerAddress::published(address),
        cert: device.cert.clone(),
        server_cert: device.server_cert.clone(),
    })
}

/// How a person names the server at `origin`: its host name, or "its server" for one reached
/// over iroh alone.
#[must_use]
pub fn host_of(origin: &str) -> &str {
    // A server joined over iroh has no web name: it is the workspace's own.
    if origin.starts_with(IROH_ONLY) {
        return "its server";
    }
    // A server on this computer is plain http, which a link names by its
    // address alone, as it names an https server by its name.
    origin
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
}

/// The iroh address `reached` names.
///
/// # Errors
/// The endpoint id is no key.
pub fn address_of(reached: &Reached) -> Result<iroh::EndpointAddr> {
    let id = iroh::EndpointId::from_bytes(&reached.endpoint)
        .map_err(|_| anyhow!("this ticket names no device: ask for a new one"))?;
    let mut addr = iroh::EndpointAddr::new(id);
    if let Some(relay) = reached
        .relay
        .as_deref()
        .and_then(|url| url.parse::<iroh::RelayUrl>().ok())
    {
        addr = addr.with_relay_url(relay);
    }
    for direct in &reached.direct {
        addr = addr.with_ip_addr(*direct);
    }
    Ok(addr)
}

/// Where `addr` is reached, as a ticket and its answer carry it.
#[must_use]
pub fn reached_of(addr: &iroh::EndpointAddr) -> Reached {
    Reached {
        endpoint: *addr.id.as_bytes(),
        relay: addr.relay_urls().next().map(ToString::to_string),
        direct: addr.ip_addrs().copied().collect(),
    }
}

/// The site a computer is shown when the device that adds it enters no server's workspace but
/// its own: the same one an invitation over iroh names.
const FOUNDED_SITE: &str = "https://tilo.sh/";

/// Where a computer that a device logged in as `login` adds enters: the workspace and server that
/// login names.
///
/// # Errors
/// The login names no server any more ([`LOGIN_ENDED`]).
pub fn login_entry(login: &Device) -> Result<Entry, String> {
    let published = login
        .server_address
        .as_ref()
        .ok_or_else(|| LOGIN_ENDED.to_owned())?;
    let mut server = reached_of(&published.endpoint_addr);
    if server.relay.is_none() {
        server.relay.clone_from(&published.relay_url);
    }
    Ok(Entry {
        workspace: login.workspace.clone(),
        workspace_name: login.workspace_name.clone(),
        server_cert: login.server_cert.clone(),
        server,
        site: login.site.clone(),
        host_origin: login.host_origin.clone(),
    })
}

/// Where a computer that a device with no login adds enters: `workspace`, named `name`, which the
/// device holds, through its `endpoint` and the certificate `server_cert` its workspace service
/// proves.
#[must_use]
pub fn founded_entry(
    endpoint: &iroh::Endpoint,
    server: Reached,
    (workspace, name): (String, String),
    server_cert: tilo_user_identity::DeviceCert,
) -> Entry {
    Entry {
        workspace,
        workspace_name: Some(name),
        server_cert,
        server,
        site: FOUNDED_SITE.to_owned(),
        host_origin: format!("{IROH_ONLY}{}", endpoint.id()),
    }
}

/// The login `answer` makes of this computer, for `agent`.
#[must_use]
pub fn device_of(answer: CertifyAnswer, agent: &str) -> Device {
    let enter = answer.enter;
    let address = address_of(&enter.server)
        .ok()
        .map(|endpoint_addr| ServerAddress {
            relay_url: enter.server.relay.clone(),
            endpoint_addr,
            web: None,
        });
    Device {
        site: enter.site,
        host_origin: enter.host_origin,
        workspace: enter.workspace,
        workspace_name: enter.workspace_name,
        agent: agent.to_owned(),
        cert: answer.cert,
        server_cert: enter.server_cert,
        server_address: address,
    }
}

/// What `devices#logIn` answers: the device this computer became, and for how many days its
/// certificate holds.
#[must_use]
pub fn logged_in(device: &Device) -> serde_json::Value {
    let days = device.cert.expires_at_ns.map_or(0, |end| {
        end.saturating_sub(device.cert.issued_at_ns) / (24 * 3600 * 1_000_000_000)
    });
    serde_json::json!({
        "label": device.label(),
        "days": days,
        "workspace": device.workspace,
        "workspace_name": device.workspace_name,
        "host_origin": device.host_origin,
    })
}

/// How many times the call asking the device to certify this computer is sent.
const CERTIFY_TRIES: u32 = 3;

/// Log this computer in with `ticket`, which another of the person's devices issued: that device
/// has the person's root certify this computer's key `key`, for `agent`, listed as `label`, asked
/// over `endpoint`. The certificate it answers is filed among the device's certificates in
/// `place` and made this account's identity ([`adopt`]); the device this computer became, and the
/// server it enters through, are answered to the daemon, which keeps them in memory alone.
///
/// The one way a computer becomes one of the person's devices: `tilo login <ticket>` through the
/// daemon's `devices#logIn`, and a ticket handed to the daemon at its first boot.
///
/// # Errors
/// The text is no ticket, the issuing device is not reached, the ticket is spent, wrong or ran
/// out, the person declined, or the certificate cannot be kept.
pub async fn log_in(
    key: &SigningKey,
    endpoint: &iroh::Endpoint,
    place: &tilo_device_identity::login::Place,
    ticket: &str,
    agent: &str,
    label: Option<&str>,
) -> Result<Device> {
    let ticket = tilo_device_identity::login::Ticket::parse(ticket)
        .map_err(|_| anyhow!("This is not a Tilo ticket: ask for a new one."))?;
    if ticket.direction != tilo_device_identity::login::Direction::Login {
        return Err(anyhow!(
            "That ticket signs a browser in: run `tilo device add <ticket>` with it on this \
             computer."
        ));
    }
    let answer = certified_with(key, endpoint, &ticket, agent, label).await?;
    if let Some(grant) = &answer.agent_grant {
        tilo_device_identity::login::file_agent_grant(place, grant)
            .map_err(|error| anyhow!("keeping this computer's agent grant: {error:#}"))?;
    }
    let device = device_of(answer, agent);
    // Where the login enters outlives this process: a daemon that starts again, as this
    // computer's or an app's own, reads it before it holds a copy of the person's own workspace.
    // The entry is written before the certificate, so a login stopped between the two leaves
    // what a start finishes from rather than a certificate naming nowhere to enter.
    tilo_device_identity::login::file_login(place, &device)
        .map_err(|error| anyhow!("keeping this computer's login: {error:#}"))?;
    adopt(place, &device.cert)?;
    Ok(device)
}

/// Make `cert`, which the person's root signed for this computer's device key, this account's
/// identity: the identity service signs for apps here as its person from then on, as on a device
/// enrolled any other way. A computer that holds the person's root is theirs already, and one
/// enrolled for another person (the root it made for itself before it logged in, or an earlier
/// login's) becomes this person's: they just chose it.
///
/// # Errors
/// The identity cannot be written.
pub fn adopt(
    place: &tilo_device_identity::login::Place,
    cert: &tilo_user_identity::DeviceCert,
) -> Result<()> {
    if cert.capabilities.can_admit_devices {
        return Ok(());
    }
    let dir = tilo_identity::store::account_identity_dir_from_env()
        .map_err(|error| anyhow!("this account's identity: {error}"))?;
    tilo_identity::provisioning::adopt_login_certificate(
        &dir,
        place.keys(),
        cert,
        tilo_clock::unix_now_ns(),
    )
    .map_err(|error| anyhow!("making this computer's certificate its identity: {error}"))
}

/// [`log_in`] from this process, on an endpoint of its own for the time the login takes: how a
/// computer no person's certificate names yet logs in, whose daemon serves the device key alone
/// and runs no endpoint of its own until then.
///
/// # Errors
/// As [`log_in`], and when this computer's endpoint does not bind.
pub async fn log_in_here(
    key: &SigningKey,
    place: &tilo_device_identity::login::Place,
    ticket: &str,
    agent: &str,
    label: Option<&str>,
) -> Result<Device> {
    let parsed = tilo_device_identity::login::Ticket::parse(ticket.trim())
        .map_err(|_| anyhow!("This is not a Tilo ticket: ask for a new one."))?;
    let endpoint = tilo_server_client::ServerAddress::at(address_of(&parsed.issuer)?)
        .bind(Some(key.to_bytes()))
        .await
        .map_err(|error| anyhow!("this computer's endpoint: {error}"))?;
    let logged_in = log_in(key, &endpoint, place, ticket.trim(), agent, label).await;
    endpoint.close().await;
    logged_in
}

/// Ask the device that issued `ticket` to have the person's root certify `key`, for `agent`,
/// listed as `label`: its answer, once the person approved. A call lost on its way is asked again
/// with the same invocation, which the issuer answers where the call is.
async fn certified_with(
    key: &SigningKey,
    endpoint: &iroh::Endpoint,
    ticket: &tilo_device_identity::login::Ticket,
    agent: &str,
    label: Option<&str>,
) -> Result<CertifyAnswer> {
    use tilo_actions::remote::{ActionCallError, InvokeRequest, RemoteActionTarget};
    use tilo_device_identity::login::{
        CERTIFY, CertifyInput, PROVIDER, RESOURCE, SCOPE, TICKET_LIFETIME_NS,
    };
    let issuer = address_of(&ticket.issuer)?;
    let dialed = tilo_server_client::ServerAddress::at(issuer);
    let input = CertifyInput {
        secret: ticket.secret_hex(),
        device_public_key: hex::encode(key.verifying_key().to_bytes()),
        agent: agent.to_owned(),
        label: label.map(str::to_owned),
        tilo_os: tilo_identity::provisioning::runs_tilo_os(),
        // The agent's own key, which only the person's root certifies: asked in this same yes.
        agent_key: Some(hex::encode(
            tilo_device_identity::login::login_agent_key(key, agent)
                .verifying_key()
                .to_bytes(),
        )),
    };
    let serde_json::Value::Object(argument) = serde_json::to_value(&input)? else {
        return Err(anyhow!("the certify input is an object"));
    };
    // Asked as this computer's own key, the one the certificate is for: a daemon's shared action
    // service signs as its workspace service instead.
    let device = Arc::new(
        tilo_peer_state::actions::ActionService::new(
            key.clone(),
            Arc::new(tilo_peer_state::actions::NoActions),
        )
        .remote(endpoint, &dialed.addr(), SCOPE),
    );
    let request = InvokeRequest::plain(
        RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(RESOURCE, CERTIFY),
        },
        argument,
    );
    let now = std::time::Instant::now();
    let deadline = now
        .checked_add(std::time::Duration::from_nanos(TICKET_LIFETIME_NS))
        .unwrap_or(now);
    let mut sent = 1;
    let settled = loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let answer = Arc::clone(&device)
            .invoke_until_settled(request.clone(), left)
            .await;
        match answer {
            Some(Err(error))
                if sent < CERTIFY_TRIES && matches!(error, ActionCallError::Unavailable { .. }) =>
            {
                sent = sent.saturating_add(1);
            }
            answer => break answer,
        }
    };
    match settled {
        Some(Ok(tilo_actions::InvocationUpdate::Succeeded { output, .. })) => output
            .value
            .and_then(|value| serde_json::from_value(value).ok())
            .ok_or_else(|| anyhow!(TOO_OLD)),
        Some(Ok(tilo_actions::InvocationUpdate::Failed { error, .. })) => Err(anyhow!(
            "Your device didn't add this computer: {}.",
            error.message.trim_end_matches('.')
        )),
        Some(Ok(_)) | None => Err(anyhow!(UNREACHED)),
        Some(Err(error)) => Err(anyhow!(certify_refused(&error))),
    }
}

/// What a call the device that made a ticket did not take says.
#[must_use]
pub fn certify_refused(error: &tilo_actions::remote::ActionCallError) -> String {
    use tilo_actions::remote::ActionCallError;
    match error {
        ActionCallError::Refused { reason } => {
            format!(
                "Your device didn't take this ticket: {}.",
                reason.trim_end_matches('.')
            )
        }
        ActionCallError::UnknownAction => TOO_OLD.to_owned(),
        ActionCallError::Unavailable { reason } => format!(
            "The device that made this ticket did not take it: {}. If its `tilo device add` \
             ended, ask for a new ticket.",
            reason.trim_end_matches('.')
        ),
        _ => "The device that made this ticket can't be reached from here: it may be asleep, or \
              its `tilo device add` ended. Ask for a new ticket."
            .to_owned(),
    }
}

/// Log this computer in at the server `host` names (the line it keeps in `web-host.json`), as
/// the device whose key is `key` and whose certificate `cert` the person's root signed here: a
/// computer that holds the root needs no ticket, since nobody else is asked to certify it. The
/// server's own list of the person's workspaces names the one the login enters first (`asked`,
/// else [`choose_workspace`]'s), and the server puts this device in that workspace's roster; the
/// daemon serving the login then takes every other one of that list in as well, and answers the
/// server's asks for the content it holds of them.
///
/// # Errors
/// `host` names no address, the server is not reached or refuses this device, or it keeps no
/// workspace of the person's (none called `asked`).
pub async fn log_in_at(
    key: &SigningKey,
    cert: &tilo_user_identity::DeviceCert,
    host: tilo_server_protocol::web::PageHost,
    asked: Option<&str>,
) -> Result<Device> {
    let address: ServerAddress = host
        .address
        .ok_or_else(|| anyhow!("that server names no address to reach it at"))?
        .into();
    let host_origin = host
        .origin
        .clone()
        .unwrap_or_else(|| format!("{IROH_ONLY}{}", address.endpoint_addr.id));
    let device = Device {
        site: host.origin.map_or_else(
            || "https://tilo.sh/".to_owned(),
            |origin| format!("{origin}/"),
        ),
        host_origin,
        // Where the session starts, until the server's list names the workspace it enters.
        workspace: tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key),
        workspace_name: None,
        // The person's own device: no agent's run.
        agent: String::new(),
        cert: cert.clone(),
        server_cert: host.server_cert,
        server_address: Some(address.clone()),
    };
    let signed = signed_over_iroh(&device, &address)?;
    let session = Entered::connect(&signed, Arc::new(key.clone()));
    let chosen = async {
        session.connected().await.map_err(|refusal| {
            debug_why("dialing the server", &refusal);
            anyhow!("{refusal}")
        })?;
        let listed = kept_here(&session, &cert.user_public_key).await?;
        let (workspace, name) = choose_workspace(&listed, asked)?;
        // Entered here, the server puts this device in the workspace's roster, as a ticket's
        // issuer does for the device it certifies: the server's sync with this device's own copy
        // of the workspace checks the roster before it reads a frame of it.
        session
            .let_in(&workspace)
            .await
            .map_err(|refusal| anyhow!("{refusal}"))?;
        anyhow::Ok((workspace, name))
    }
    .await;
    session.close();
    let (workspace, name) = chosen?;
    Ok(Device {
        workspace,
        workspace_name: Some(name).filter(|name| !name.trim().is_empty()),
        ..device
    })
}

/// The workspaces of `person`'s the server `session` reached keeps: what it answers its own
/// `workspace.list` with, each one it hosts whose people name them. The person's list in their
/// own workspace is not read: a server that keeps a workspace for them (its operator made them
/// its owner, or an invitation let them in) holds their own workspace only when it made it, and
/// a computer that holds their root keeps that one itself.
///
/// # Errors
/// The server did not answer or refused, or keeps no workspace of theirs.
async fn kept_here(
    session: &Entered,
    person: &[u8; 32],
) -> Result<Vec<tilo_server_protocol::workspaces::ListedWorkspace>> {
    use tilo_server_protocol::workspaces::{
        HOST_ACTIONS_PROVIDER, HOST_WORKSPACES_RESOURCE, LIST_WORKSPACES, ListedWorkspace,
        WorkspaceListing,
    };
    let answered = session
        .ask_host(
            tilo_session_client::session::HOST_ITSELF,
            tilo_actions::remote::RemoteActionTarget {
                provider: HOST_ACTIONS_PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(
                    HOST_WORKSPACES_RESOURCE,
                    LIST_WORKSPACES,
                ),
            },
            serde_json::Map::new(),
        )
        .await
        .map_err(|refusal| anyhow!("{refusal}"))?;
    let kept: Vec<WorkspaceListing> = serde_json::from_value(answered)
        .map_err(|error| anyhow!("the server answered no list of workspaces: {error}"))?;
    if kept.is_empty() {
        return Err(anyhow!(
            "{}",
            tilo_session_client::device::DeviceRefusal::of(
                &tilo_actions::remote::not_on_this_server(person)
            )
        ));
    }
    Ok(kept
        .into_iter()
        .map(|kept| ListedWorkspace {
            workspace: kept.workspace,
            name: kept.name,
            host: None,
            role: kept.role,
            labels: kept.labels,
            made_at_ms: kept.made_at_ms,
            unattended: kept.unattended,
        })
        .collect())
}

/// The workspace a held login enters: the one `asked` names (its id, or its name in any case),
/// else the first the person made of their own, else the first they were let in to. A login names
/// no workspace to have every one of the person's: the peer it starts gives each of the others a
/// folder as well, so the one entered first is only where it starts.
///
/// # Errors
/// `asked` names none of them, or there are none.
pub fn choose_workspace(
    listed: &[tilo_server_protocol::workspaces::ListedWorkspace],
    asked: Option<&str>,
) -> Result<(String, String)> {
    let pick = |found: &tilo_server_protocol::workspaces::ListedWorkspace| {
        (found.workspace.clone(), found.name.clone())
    };
    if let Some(asked) = asked.map(str::trim).filter(|asked| !asked.is_empty()) {
        return listed
            .iter()
            .find(|found| {
                found.workspace.eq_ignore_ascii_case(asked)
                    || found.name.eq_ignore_ascii_case(asked)
            })
            .map(pick)
            .ok_or_else(|| {
                anyhow!(
                    "You have no workspace called \"{asked}\" there; {}",
                    names_of(listed)
                )
            });
    }
    let first = |own: bool| {
        listed
            .iter()
            .filter(|found| !own || found.role.as_deref() == Some("owner"))
            .min_by_key(|found| {
                (
                    found.made_at_ms.unwrap_or(i64::MAX),
                    found.workspace.clone(),
                )
            })
    };
    first(true)
        .or_else(|| first(false))
        .map(pick)
        .ok_or_else(|| anyhow!("You have no workspace there yet: make one in Tilo first."))
}

fn names_of(listed: &[tilo_server_protocol::workspaces::ListedWorkspace]) -> String {
    let names: Vec<_> = listed
        .iter()
        .map(|found| format!("\"{}\"", found.name))
        .collect();
    format!("yours are {}.", names.join(", "))
}

#[cfg(test)]
#[path = "enter_tests.rs"]
mod enter_tests;
