//! Signing in to a connected service by its OAuth 2.1 / PKCE / static-token flow.
//!
//! A service that wants a sign-in says where its sign-ins are issued (its
//! protected-resource metadata), and the issuer says where a person signs
//! in and where a code is exchanged (its authorization-server metadata).
//! Every address the service or its issuer names is data from outside and is
//! asked through the one guarded way ([`super::wire`]), like the service
//! itself; no redirect is followed at any step.
//!
//! What the issuer hands out is kept in the workspace's vault and nowhere
//! else: the token the service takes belongs to the service's own address,
//! the token that renews it to the address it is renewed at, and each is
//! handed out only there ([`accounts::vault_items::VaultItems::use_as`]). A
//! connection keeps which items they are. Nothing here logs a token, a code
//! or an address that carries one.

use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::LazyLock;
use std::time::Duration;

use accounts::vault_items::{ItemId, ItemKind, NewItem, Place, Released};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use tilo_lock::ttl_map::TtlMap;
use tilo_net::{HeaderValue, Url};

use crate::VaultAt;

use super::address::{Address, reached_by, site_of};
use super::said;
use super::wire::{Ask, Destinations, Problem, Reach, Wire, is_non_public_literal};

/// How long a step of a sign-in may take the service.
const STEP_WAIT: Duration = Duration::from_secs(20);
/// The most of one answer of a sign-in that is read.
const MAX_STEP_BYTES: usize = 256 * 1024;
/// How long a person has to come back from the service's sign-in.
const SIGN_IN_TIME_MS: u64 = 10 * 60 * 1000;
/// How long a single-use hosted OAuth start ticket remains valid.
pub(crate) const START_TICKET_TIME_MS: u64 = 2 * 60 * 1000;
/// The longest address a browser is sent back to.
const MAX_RETURN_BYTES: usize = 2_048;
/// The most sign-ins begun and not finished that are remembered.
const MAX_BEGUN: usize = 1_024;
const MAX_SECRET_BYTES: usize = 256;
const MAX_CLIENT_ID_BYTES: usize = 512;
const MAX_CLIENT_SECRET_BYTES: usize = 1_024;
const MAX_BEARER_TOKEN_BYTES: usize = 4_096;
const FORM_URLENCODED: &str = "application/x-www-form-urlencoded";

pub(crate) const HOSTED_START_PATH: &str = "/peer/v1/oauth/start/";
pub(crate) const HOSTED_CALLBACK_PATH: &str = "/peer/v1/oauth/callback";
pub(crate) const HOSTED_CLIENT_METADATA_PATH: &str = "/peer/v1/oauth/client.json";

pub(crate) const NO_WAY: &str = "The service does not say how to sign in to it";
pub(crate) const NO_DYNAMIC_REGISTRATION: &str = "This service does not support automatic OAuth registration — provide a pre-registered OAuth clientId or an API key/token";
pub(crate) const INVALID_CLIENT_ID: &str =
    "The OAuth clientId must be non-empty, at most 512 bytes, and contain no control characters";
pub(crate) const INVALID_CLIENT_SECRET: &str = "The OAuth clientSecret must be non-empty, at most 1024 bytes, and contain no control characters";
pub(crate) const INVALID_TOKEN: &str =
    "The access token must be non-empty, at most 4096 bytes, and contain no control characters";
pub(crate) const BEGIN_AGAIN: &str =
    "That sign-in was not begun here or took too long. Begin it again";
const NOT_SIGNED_IN: &str = "The service did not sign you in";
const NO_VAULT: &str = "The vault is unavailable";
const TOO_MANY: &str = "Too many sign-ins are under way. Try again in a few minutes";

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes by reference"
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

/// How a service says its person signs in. Nothing of it is secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Way {
    /// Who issues its sign-ins.
    pub(crate) issuer: String,
    /// Where the person's browser goes to sign in.
    pub(crate) authorize: String,
    /// Where a code is exchanged, and a sign-in renewed.
    pub(crate) token: String,
    /// Where this server makes itself known, when the issuer takes that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) register: Option<String>,
    /// What the service wants to be allowed, when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scope: Option<String>,
    /// The name the service gives itself there, when it gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
    /// Whether the authorization server advertises MCP Client ID Metadata Document support.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) cimd_supported: bool,
}

impl Way {
    /// The site the person signs in at, by name.
    pub(crate) fn site(&self) -> Option<String> {
        tilo_failure::ignored!(
            "a way to sign in whose address does not read names no site to show",
            Url::parse(&self.authorize).ok()
        )
        .map(|url| site_of(&url))
    }
}

/// What this server is known as at an issuer, for one place a browser comes back to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Client {
    pub(crate) id: String,
    pub(crate) return_to: String,
    /// Vault item id holding a confidential OAuth `client_secret`, if supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) secret_item: Option<String>,
}

/// Optional caller-supplied pre-registered OAuth client credentials.
#[derive(Clone, Copy, Default)]
pub(crate) struct SuppliedClient<'a> {
    pub(crate) id: Option<&'a str>,
    pub(crate) secret: Option<&'a str>,
}

impl<'a> SuppliedClient<'a> {
    pub(crate) const fn new(id: Option<&'a str>, secret: Option<&'a str>) -> Self {
        Self { id, secret }
    }
}

/// Which items of the workspace's vault a connection signs in with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Tokens {
    /// The item the service takes.
    pub(crate) access: String,
    /// The item that renews it, when the issuer gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) renewal: Option<String>,
    /// When the service stops taking the first, when the issuer said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) expires_ms: Option<u64>,
}

/// A sign-in begun and not yet finished. Kept in memory alone: its proof key
/// is a secret of the minutes the sign-in takes.
struct Begun {
    state: String,
    verifier: String,
}

struct HostedTicket {
    state_hash: [u8; 32],
    authorize_url: String,
}

struct HostedBegun {
    person: [u8; 32],
    workspace: String,
    root: PathBuf,
    connection_id: String,
    address: Address,
    way: Way,
    client: Client,
    verifier: String,
    browser_nonce_hash: Option<[u8; 32]>,
}

/// Target connection for a server-hosted, browser-bound OAuth flow.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HostedTarget<'a> {
    pub(crate) person: [u8; 32],
    pub(crate) workspace: &'a str,
    pub(crate) root: &'a Path,
    pub(crate) id: &'a str,
}

/// Parameters delivered by an OAuth redirect callback and its browser-binding cookie.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HostedCallback<'a> {
    pub(crate) state: &'a str,
    pub(crate) cookie_nonce: Option<&'a str>,
    pub(crate) code: Option<&'a str>,
    pub(crate) iss: Option<&'a str>,
    pub(crate) error: Option<&'a str>,
}

/// Public outcome of completing a hosted OAuth callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostedOutcome {
    pub(crate) person: [u8; 32],
    pub(crate) connection_id: String,
    pub(crate) cancelled: bool,
}

/// Validated hosted callback ready to either record cancellation or exchange its code.
pub(crate) struct HostedTaken {
    pub(crate) person: [u8; 32],
    pub(crate) workspace: String,
    pub(crate) root: PathBuf,
    pub(crate) connection_id: String,
    pub(crate) action: HostedAction,
}

pub(crate) struct HostedExchange {
    pub(crate) address: Address,
    pub(crate) way: Way,
    pub(crate) client: Client,
    pub(crate) code: String,
    pub(crate) verifier: String,
}

pub(crate) enum HostedAction {
    Cancelled,
    Exchange(Box<HostedExchange>),
}

/// Per-service store for in-flight OAuth sign-ins and single-use hosted start tickets.
pub(crate) struct SignInStore {
    begun: TtlMap<(PathBuf, String), Begun, u64>,
    start_tickets: TtlMap<[u8; 32], HostedTicket, u64>,
    hosted_states: TtlMap<[u8; 32], HostedBegun, u64>,
}

impl SignInStore {
    pub(crate) fn new() -> Self {
        Self {
            begun: TtlMap::new(Duration::from_millis(SIGN_IN_TIME_MS), MAX_BEGUN),
            start_tickets: TtlMap::new(Duration::from_millis(START_TICKET_TIME_MS), MAX_BEGUN),
            hosted_states: TtlMap::new(Duration::from_millis(SIGN_IN_TIME_MS), MAX_BEGUN),
        }
    }
}

impl Default for SignInStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Shared fallback store used by direct low-level helpers and unit tests.
#[cfg(test)]
pub(crate) static DEFAULT_STORE: LazyLock<SignInStore> = LazyLock::new(SignInStore::new);

/// Render the MCP OAuth Client ID Metadata Document JSON for an HTTPS `public_origin`.
pub(crate) fn oauth_client_metadata_json(public_origin: &str) -> Result<String, String> {
    let origin = hosted_origin(public_origin)
        .filter(|o| o.starts_with("https://"))
        .ok_or_else(|| "OAuth client metadata requires an https public origin".to_owned())?;
    let doc = json!({
        "client_id": format!("{origin}{HOSTED_CLIENT_METADATA_PATH}"),
        "client_name": "Tilo",
        "client_uri": origin,
        "redirect_uris": [format!("{origin}{HOSTED_CALLBACK_PATH}")],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    serde_json::to_string(&doc)
        .map_err(|error| format!("could not encode OAuth client metadata: {error}"))
}

/// Encode `bytes` in standard or URL-safe base64.
pub(crate) fn base64_encode(bytes: &[u8], url_safe: bool, pad: bool) -> String {
    tilo_actions::text::base64_encode(bytes, url_safe, pad)
}

/// `bytes` in the URL-safe base64 alphabet, unpadded.
pub(crate) fn base64url(bytes: &[u8]) -> String {
    base64_encode(bytes, true, false)
}

/// A fresh secret no one can guess, as text a URL carries.
fn unguessable() -> String {
    base64url(&rand::random::<[u8; 32]>())
}

fn sha256(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn valid_secret(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_SECRET_BYTES
}

fn same_issuer(left: &str, right: &str) -> bool {
    left.trim_end_matches('/') == right.trim_end_matches('/')
}

/// Whether `a` and `b` are equal in constant time for equal lengths.
fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |d, (l, r)| d | (l ^ r)) == 0
}

/// `pairs` as a form a token endpoint reads.
fn form(pairs: &[(&str, &str)]) -> Vec<u8> {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let digit = |nibble: u8| DIGITS.get(usize::from(nibble)).copied().unwrap_or(b'0');
    let mut out = Vec::new();
    for (index, (name, value)) in pairs.iter().enumerate() {
        if index > 0 {
            out.push(b'&');
        }
        for (part, sep) in [(name, Some(b'=')), (value, None)] {
            for byte in part.bytes() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                    out.push(byte);
                } else {
                    out.extend_from_slice(&[b'%', digit(byte >> 4), digit(byte & 0x0f)]);
                }
            }
            if let Some(sep) = sep {
                out.push(sep);
            }
        }
    }
    out
}

fn safe_url(named: &str, allow_query: bool) -> Option<Url> {
    let url = Url::parse(named).ok()?;
    (named.len() <= MAX_RETURN_BYTES
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && (allow_query || url.query().is_none()))
    .then_some(url)
}

/// The address `named` spells, when it is one a step of a sign-in may be
/// asked at or a browser sent to: `https`, or plain only for a literal
/// address on this server's own network where its operator lets it call
/// there; with no name and password in it and no fragment.
fn endpoint(named: &str, destinations: Destinations) -> Option<Url> {
    let url = safe_url(named, true)?;
    let plain_inside =
        url.scheme() == "http" && destinations == Destinations::Any && is_non_public_literal(&url);
    (url.scheme() == "https" || plain_inside).then_some(url)
}

/// The address a browser comes back to, when `named` is one a person's own
/// app can catch: an `https` address, an address in a scheme of the app's
/// own (one with a dot in it, which no browser takes for the web), or a
/// plain address on the device itself.
fn return_address(named: &str) -> Option<Url> {
    let url = safe_url(named, false)?;
    let on_device = url.scheme() == "http"
        && matches!(reached_by(&url), Some("127.0.0.1" | "[::1]" | "localhost"));
    let apps_own = url.scheme().contains('.') && !url.cannot_be_a_base();
    (url.scheme() == "https" || on_device || apps_own).then_some(url)
}

fn hosted_origin(origin: &str) -> Option<String> {
    let normalized = origin.trim().trim_end_matches('/');
    let url = safe_url(normalized, false)?;
    (tilo_net::secure_origin(&url) && matches!(url.path(), "" | "/")).then(|| normalized.to_owned())
}

/// Ask `url` for the JSON object it answers, with `post` as a form or as
/// JSON when there is something to send.
async fn asked(
    wire: &Wire,
    url: Url,
    post: Option<(&'static str, Vec<u8>)>,
) -> Result<(u16, Map<String, Value>), Problem> {
    let mut headers = vec![("accept", HeaderValue::from_static("application/json"))];
    let post = post.map(|(kind, body)| {
        headers.push(("content-type", HeaderValue::from_static(kind)));
        body
    });
    let sent = wire
        .send(Ask {
            url,
            post,
            headers,
            wait: STEP_WAIT,
            most: MAX_STEP_BYTES,
            whole: None,
        })
        .await?;
    let answer = tilo_failure::ignored!(
        "an answer that is no JSON is judged by its status in the lines below",
        serde_json::from_slice::<Value>(&sent.body).ok()
    );
    match answer {
        Some(Value::Object(answer)) => Ok((sent.status, answer)),
        _ if (200..300).contains(&sent.status) => Err(Problem::Unreadable),
        _ => Ok((sent.status, Map::new())),
    }
}

async fn first_ok(wire: &Wire, places: Vec<Url>) -> Result<Map<String, Value>, Problem> {
    for place in places {
        if let (200, said) = asked(wire, place, None).await? {
            return Ok(said);
        }
    }
    Err(Problem::Unreadable)
}

/// The value of `name` in what a service said of where to sign in.
fn challenged(challenge: &str, name: &str) -> Option<String> {
    let after = challenge.split_once(&format!("{name}=\""))?.1;
    Some(after.split_once('"')?.0.to_owned())
}

fn text<'a>(said: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    said.get(name).and_then(Value::as_str)
}

fn well_known(base: &Url, first: Option<Url>, paths: impl IntoIterator<Item = String>) -> Vec<Url> {
    let mut places: Vec<Url> = first.into_iter().collect();
    for path in paths {
        let mut place = base.clone();
        place.set_path(&path);
        if !places.contains(&place) {
            places.push(place);
        }
    }
    places
}

/// Where the service at `address` describes itself as something to sign in
/// to: the place its answer named, when that is on the service's own site,
/// then the places every such service is asked at.
fn described_at(address: &Address, challenge: Option<&str>) -> Vec<Url> {
    let url = address.url();
    let named = challenge
        .and_then(|v| challenged(v, "resource_metadata"))
        .and_then(|named| {
            tilo_failure::ignored!(
                "a place that does not read as an address is not asked, and the usual places are",
                Url::parse(&named).ok()
            )
        })
        .filter(|named| named.origin() == url.origin() && named.query().is_none());
    let path = url.path().trim_end_matches('/');
    well_known(
        url,
        named,
        [
            format!("/.well-known/oauth-protected-resource{path}"),
            "/.well-known/oauth-protected-resource".to_owned(),
        ],
    )
}

/// Whether `resource`, the address a description is about, is the service
/// at `address`: that address, or one above it on the same site. A
/// description of something else is not this service's.
fn describes(resource: &str, address: &Address) -> bool {
    let Ok(resource) = Url::parse(resource) else {
        return false;
    };
    let (about, service) = (resource.path().trim_end_matches('/'), address.url().path());
    resource.origin() == address.url().origin()
        && resource.query().is_none()
        && service
            .strip_prefix(about)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// How the service at `address` says its person signs in, read after it
/// answered `challenge` to a request that carried no sign-in.
pub(crate) async fn discover(
    reach: &Reach,
    address: &Address,
    challenge: Option<&str>,
) -> Result<Way, Problem> {
    let wire = Wire::new(reach)?;
    let described = first_ok(&wire, described_at(address, challenge)).await?;
    if !text(&described, "resource").is_some_and(|resource| describes(resource, address)) {
        return Err(Problem::Unreadable);
    }
    let issuer = described
        .get("authorization_servers")
        .and_then(Value::as_array)
        .and_then(|issuers| issuers.first())
        .and_then(Value::as_str)
        .ok_or(Problem::Unreadable)?;
    let issuer_url = endpoint(issuer, reach.destinations)
        .filter(|issuer| issuer.query().is_none())
        .ok_or(Problem::NotCalled)?;
    let path = issuer_url.path().trim_end_matches('/');
    let offers = first_ok(
        &wire,
        well_known(
            &issuer_url,
            None,
            [
                format!("/.well-known/oauth-authorization-server{path}"),
                format!("/.well-known/openid-configuration{path}"),
                format!("{path}/.well-known/openid-configuration"),
            ],
        ),
    )
    .await?;
    // What describes an issuer names that issuer, and the issuer proves a
    // code with a hashed key: a sign-in without that is not begun.
    let same = text(&offers, "issuer").is_some_and(|named| same_issuer(named, issuer));
    let proves = offers
        .get("code_challenge_methods_supported")
        .and_then(Value::as_array)
        .is_some_and(|methods| methods.iter().any(|method| method == "S256"));
    if !same || !proves {
        return Err(Problem::Unreadable);
    }
    let named = |name: &str| {
        text(&offers, name)
            .filter(|named| endpoint(named, reach.destinations).is_some())
            .map(str::to_owned)
    };
    let authorize = named("authorization_endpoint").ok_or(Problem::Unreadable)?;
    let scope = challenge
        .and_then(|challenge| challenged(challenge, "scope"))
        .filter(|scope| scope.len() <= 1_024 && !scope.chars().any(char::is_control))
        .or_else(|| {
            if !authorize.ends_with("/oauth/v2_user/authorize") {
                return None;
            }
            let joined = described
                .get("scopes_supported")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                .collect::<Vec<_>>()
                .join(",");
            (!joined.is_empty() && joined.len() <= 1_024).then_some(joined)
        });
    Ok(Way {
        issuer: issuer.to_owned(),
        authorize,
        token: named("token_endpoint").ok_or(Problem::Unreadable)?,
        register: named("registration_endpoint"),
        scope,
        name: text(&described, "resource_name")
            .map(|name| said::line(name, said::MAX_NAME_CHARS))
            .filter(|name| !name.is_empty()),
        cimd_supported: offers
            .get("client_id_metadata_document_supported")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn parse_bounded(raw: &str, max: usize, err: &'static str) -> Result<String, String> {
    let trimmed = raw.trim();
    (!raw.chars().any(char::is_control) && !trimmed.is_empty() && trimmed.len() <= max)
        .then(|| trimmed.to_owned())
        .ok_or_else(|| err.to_owned())
}

pub(crate) fn parse_bearer_token(raw: &str) -> Result<String, String> {
    parse_bounded(raw, MAX_BEARER_TOKEN_BYTES, INVALID_TOKEN)
}

fn place(of: &str) -> Result<Place, String> {
    Place::parse(of).map_err(|_| NO_VAULT.to_owned())
}

async fn store_vault_key(
    vault: VaultAt<'_>,
    at: &str,
    secret: String,
    context: &'static str,
) -> Result<String, String> {
    let at = place(at)?;
    vault
        .changing(|items| {
            let item = items.add(NewItem::new(ItemKind::Key, vec![at], String::new(), secret))?;
            Ok(item.id.as_str().to_owned())
        })
        .await
        .map_err(|error| {
            tracing::warn!(%error, "{context}");
            NO_VAULT.to_owned()
        })
}

/// Remove a stored OAuth `client_secret` item from `vault`, if present.
pub(crate) async fn forget_client_secret(vault: VaultAt<'_>, client: &Client) {
    let Some(id) = client.secret_item.as_deref().and_then(ItemId::parse) else {
        return;
    };
    let removed = vault
        .changing(|items| {
            items.remove(&id);
            Ok(())
        })
        .await;
    if let Err(error) = removed {
        tracing::warn!(%error, "a connection client secret could not be taken out of the vault");
    }
}

/// Seal a static bearer token / API key in `vault`, bound to `address`.
pub(crate) async fn keep_bearer(
    vault: VaultAt<'_>,
    address: &Address,
    token: &str,
) -> Result<Tokens, String> {
    let clean = parse_bearer_token(token)?;
    let ctx = "a connection bearer token could not be kept in the workspace's vault";
    let access = store_vault_key(vault, address.as_str(), clean, ctx).await?;
    Ok(Tokens {
        access,
        renewal: None,
        expires_ms: None,
    })
}

/// Make this server known to the issuer of `way` as a public client whose
/// browser comes back to `return_to`.
async fn register(reach: &Reach, way: &Way, return_to: &str) -> Result<Client, String> {
    let Some(register_url) = way.register.as_deref() else {
        tracing::warn!(
            issuer = %way.issuer,
            "connection sign-in issuer offers no dynamic client registration endpoint"
        );
        return Err(NO_DYNAMIC_REGISTRATION.to_owned());
    };
    let register = endpoint(register_url, reach.destinations).ok_or(NO_WAY)?;
    let known_as = json!({
        "client_name": "Tilo",
        "redirect_uris": [return_to],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let wire = Wire::new(reach).map_err(|_| NO_WAY)?;
    let body = serde_json::to_vec(&known_as).map_err(|_| NO_WAY)?;
    match asked(&wire, register, Some(("application/json", body))).await {
        Ok((200..=299, said)) => text(&said, "client_id")
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= MAX_CLIENT_ID_BYTES
                    && !id.chars().any(char::is_control)
            })
            .map(|id| Client {
                id: id.to_owned(),
                return_to: return_to.to_owned(),
                secret_item: None,
            })
            .ok_or_else(|| NO_WAY.to_owned()),
        Ok((status, _)) => {
            tracing::warn!(
                issuer = %way.issuer,
                status,
                "connection sign-in dynamic client registration was refused"
            );
            Err(NO_WAY.to_owned())
        }
        Err(problem) => {
            tracing::warn!(issuer = %way.issuer, ?problem, "connection sign-in registration failed");
            Err(NO_WAY.to_owned())
        }
    }
}

struct PreparedSignIn {
    client: Client,
    state: String,
    verifier: String,
    authorize_url: String,
}

async fn prepare_sign_in(
    vault: VaultAt<'_>,
    reach: &Reach,
    address: &Address,
    (way, known): (&Way, Option<&Client>),
    (redirect_uri, supplied): (&str, SuppliedClient<'_>),
) -> Result<PreparedSignIn, String> {
    let mut newly_stored = false;
    let ctx = "a connection client secret could not be kept in the workspace's vault";
    let client = match (supplied.id, known.filter(|k| k.return_to == redirect_uri)) {
        (Some(raw_id), _) => {
            let id = parse_bounded(raw_id, MAX_CLIENT_ID_BYTES, INVALID_CLIENT_ID)?;
            let secret_item = match supplied.secret {
                Some(raw) => {
                    let clean = parse_bounded(raw, MAX_CLIENT_SECRET_BYTES, INVALID_CLIENT_SECRET)?;
                    newly_stored = true;
                    Some(store_vault_key(vault, &way.token, clean, ctx).await?)
                }
                None => known
                    .filter(|k| k.id == id)
                    .and_then(|k| k.secret_item.clone()),
            };
            Client {
                id,
                return_to: redirect_uri.to_owned(),
                secret_item,
            }
        }
        (None, Some(k)) => {
            if let Some(raw) = supplied.secret {
                let clean = parse_bounded(raw, MAX_CLIENT_SECRET_BYTES, INVALID_CLIENT_SECRET)?;
                newly_stored = true;
                Client {
                    id: k.id.clone(),
                    return_to: k.return_to.clone(),
                    secret_item: Some(store_vault_key(vault, &way.token, clean, ctx).await?),
                }
            } else {
                k.clone()
            }
        }
        (None, None) => register(reach, way, redirect_uri).await?,
    };
    let (state, verifier) = (unguessable(), unguessable());
    let Some(mut open) = endpoint(&way.authorize, reach.destinations) else {
        if newly_stored {
            forget_client_secret(vault, &client).await;
        }
        return Err(NO_WAY.to_owned());
    };
    let challenge = base64url(&sha256(&verifier));
    let scope_param = if open.path().ends_with("/oauth/v2_user/authorize") {
        "user_scope"
    } else {
        "scope"
    };
    {
        let mut asking = open.query_pairs_mut();
        asking
            .append_pair("response_type", "code")
            .append_pair("client_id", &client.id)
            .append_pair("redirect_uri", &client.return_to)
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("resource", address.as_str());
        if let Some(scope) = &way.scope {
            asking.append_pair(scope_param, scope);
        }
    }
    Ok(PreparedSignIn {
        client,
        state,
        verifier,
        authorize_url: open.into(),
    })
}

/// Begin an app-caught sign-in to the connection `id` under `root`.
pub(crate) async fn begin(
    store: &SignInStore,
    (root, id, vault): (&Path, &str, VaultAt<'_>),
    reach: &Reach,
    address: &Address,
    (way, known): (&Way, Option<&Client>),
    (return_to, supplied): (&str, SuppliedClient<'_>),
) -> Result<(String, u64, Client), String> {
    let return_to = return_address(return_to).ok_or(
        "Where the browser comes back to is an https address, or an address your own app catches",
    )?;
    let prep = prepare_sign_in(
        vault,
        reach,
        address,
        (way, known),
        (return_to.as_str(), supplied),
    )
    .await?;
    let (now, key) = (
        tilo_clock::unix_now_ms(),
        (root.to_path_buf(), id.to_owned()),
    );
    let until_ms = now.saturating_add(SIGN_IN_TIME_MS);
    if store.begun.len_at(now) >= MAX_BEGUN && !store.begun.contains_at(&key, now) {
        if supplied.secret.is_some() {
            forget_client_secret(vault, &prep.client).await;
        }
        return Err(TOO_MANY.to_owned());
    }
    store.begun.insert_until(
        key,
        Begun {
            state: prep.state,
            verifier: prep.verifier,
        },
        until_ms,
        now,
    );
    Ok((prep.authorize_url, until_ms, prep.client))
}

/// Begin a server-hosted, browser-bound OAuth sign-in flow using a single-use start ticket.
pub(crate) async fn begin_hosted(
    store: &SignInStore,
    target: HostedTarget<'_>,
    vault: VaultAt<'_>,
    reach: &Reach,
    address: &Address,
    (way, known): (&Way, Option<&Client>),
    (public_origin, supplied): (&str, SuppliedClient<'_>),
) -> Result<(String, u64, Client), String> {
    begin_hosted_at(
        store,
        (target, vault),
        reach,
        address,
        (way, known),
        (public_origin, supplied),
        tilo_clock::unix_now_ms(),
    )
    .await
}

pub(crate) async fn begin_hosted_at(
    store: &SignInStore,
    (target, vault): (HostedTarget<'_>, VaultAt<'_>),
    reach: &Reach,
    address: &Address,
    (way, known): (&Way, Option<&Client>),
    (public_origin, supplied): (&str, SuppliedClient<'_>),
    now_ms: u64,
) -> Result<(String, u64, Client), String> {
    let origin = hosted_origin(public_origin)
        .ok_or("The host's public origin is not a valid OAuth callback origin")?;
    let redirect_uri = format!("{origin}{HOSTED_CALLBACK_PATH}");
    let prep = match prepare_sign_in(
        vault,
        reach,
        address,
        (way, known),
        (&redirect_uri, supplied),
    )
    .await
    {
        Ok(p) => p,
        Err(reason)
            if supplied.id.is_none() && way.cimd_supported && origin.starts_with("https://") =>
        {
            let cimd_id = format!("{origin}{HOSTED_CLIENT_METADATA_PATH}");
            tracing::info!(
                issuer = %way.issuer,
                %reason,
                "falling back to MCP OAuth Client ID Metadata Document"
            );
            prepare_sign_in(
                vault,
                reach,
                address,
                (way, known),
                (&redirect_uri, SuppliedClient::new(Some(&cimd_id), None)),
            )
            .await?
        }
        Err(err) => return Err(err),
    };
    if store.hosted_states.len_at(now_ms) >= MAX_BEGUN
        || store.start_tickets.len_at(now_ms) >= MAX_BEGUN
    {
        if supplied.secret.is_some() {
            forget_client_secret(vault, &prep.client).await;
        }
        return Err(TOO_MANY.to_owned());
    }
    let start_ticket = unguessable();
    let (state_hash, ticket_hash, state_until_ms) = (
        sha256(&prep.state),
        sha256(&start_ticket),
        now_ms.saturating_add(SIGN_IN_TIME_MS),
    );
    store.hosted_states.insert_until(
        state_hash,
        HostedBegun {
            person: target.person,
            workspace: target.workspace.to_owned(),
            root: target.root.to_path_buf(),
            connection_id: target.id.to_owned(),
            address: address.clone(),
            way: way.clone(),
            client: prep.client.clone(),
            verifier: prep.verifier,
            browser_nonce_hash: None,
        },
        state_until_ms,
        now_ms,
    );
    store.start_tickets.insert_until(
        ticket_hash,
        HostedTicket {
            state_hash,
            authorize_url: prep.authorize_url,
        },
        now_ms.saturating_add(START_TICKET_TIME_MS),
        now_ms,
    );
    Ok((
        format!("{origin}{HOSTED_START_PATH}{start_ticket}"),
        state_until_ms,
        prep.client,
    ))
}

/// Atomically consume a single-use hosted start ticket and bind a fresh browser cookie nonce.
pub(crate) fn consume_start_ticket(
    store: &SignInStore,
    raw_ticket: &str,
) -> Option<(String, String)> {
    consume_start_ticket_at(store, raw_ticket, tilo_clock::unix_now_ms())
}

pub(crate) fn consume_start_ticket_at(
    store: &SignInStore,
    raw_ticket: &str,
    now_ms: u64,
) -> Option<(String, String)> {
    if !valid_secret(raw_ticket) {
        return None;
    }
    let ticket = store.start_tickets.take_at(&sha256(raw_ticket), now_ms)?;
    let (browser_nonce, mut bound) = (unguessable(), false);
    let nonce_hash = sha256(&browser_nonce);
    store.hosted_states.retain_at(now_ms, |state_hash, entry| {
        if *state_hash == ticket.state_hash && entry.browser_nonce_hash.is_none() {
            entry.browser_nonce_hash = Some(nonce_hash);
            bound = true;
        }
        true
    });
    bound.then_some((ticket.authorize_url, browser_nonce))
}

/// What an issuer handed out, on its way into the vault.
struct Issued {
    access: String,
    renewal: Option<String>,
    expires_ms: Option<u64>,
}

/// What `answer` of a token endpoint hands out, when it hands out a bearer or
/// Slack `authed_user` token.
fn issued(answer: &Map<String, Value>) -> Option<Issued> {
    if answer.get("ok").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let source = if text(answer, "access_token").is_some_and(|a| !a.is_empty()) {
        answer
    } else if answer.get("ok").and_then(Value::as_bool) == Some(true) {
        answer.get("authed_user").and_then(Value::as_object)?
    } else {
        return None;
    };
    let access = text(source, "access_token").filter(|access| !access.is_empty())?;
    if !text(source, "token_type").is_some_and(|kind| {
        kind.eq_ignore_ascii_case("bearer") || kind.eq_ignore_ascii_case("user")
    }) {
        return None;
    }
    Some(Issued {
        access: access.to_owned(),
        renewal: text(source, "refresh_token")
            .filter(|renewal| !renewal.is_empty())
            .map(str::to_owned),
        expires_ms: source
            .get("expires_in")
            .and_then(Value::as_u64)
            .map(|seconds| tilo_clock::unix_now_ms().saturating_add(seconds.saturating_mul(1000))),
    })
}

/// Keep what an issuer handed out in the workspace's `vault`: the token the
/// service takes for the service's own address, the one that renews it for
/// the address it is renewed at, and nothing anywhere else.
async fn keep(
    vault: VaultAt<'_>,
    address: &Address,
    way: &Way,
    issued: Issued,
) -> Result<Tokens, String> {
    let access_at = place(address.as_str())?;
    let renewal_at = place(&way.token)?;
    vault
        .changing(|items| {
            let access = items.add(NewItem::new(
                ItemKind::Key,
                vec![access_at],
                String::new(),
                issued.access,
            ))?;
            let renewal = match issued.renewal {
                None => None,
                Some(renewal) => Some(
                    items
                        .add(NewItem::new(
                            ItemKind::Key,
                            vec![renewal_at],
                            String::new(),
                            renewal,
                        ))?
                        .id
                        .as_str()
                        .to_owned(),
                ),
            };
            Ok(Tokens {
                access: access.id.as_str().to_owned(),
                renewal,
                expires_ms: issued.expires_ms,
            })
        })
        .await
        .map_err(|error| {
            tracing::warn!(%error, "a sign-in could not be kept in the workspace's vault");
            NO_VAULT.to_owned()
        })
}

/// Take the items `tokens` names out of the workspace's `vault`. An item
/// that is gone already is gone.
pub(crate) async fn forget(vault: VaultAt<'_>, tokens: &Tokens) {
    let forgotten = vault
        .changing(|items| {
            for id in [Some(&tokens.access), tokens.renewal.as_ref()]
                .into_iter()
                .flatten()
            {
                if let Some(id) = ItemId::parse(id) {
                    items.remove(&id);
                }
            }
            Ok(())
        })
        .await;
    if let Err(error) = forgotten {
        tracing::warn!(%error, "a sign-in that is over could not be taken out of the vault");
    }
}

async fn release_client_secret(
    vault: VaultAt<'_>,
    way: &Way,
    client: &Client,
    by: &str,
) -> Result<Option<Released>, String> {
    let Some(raw_id) = client.secret_item.as_deref() else {
        return Ok(None);
    };
    let id = ItemId::parse(raw_id).ok_or_else(|| NOT_SIGNED_IN.to_owned())?;
    let at = Place::parse(&way.token).map_err(|_| NO_WAY.to_owned())?;
    vault
        .changing(|items| items.use_as(&id, ItemKind::Key, &[at], by))
        .await
        .map(Some)
        .map_err(|_| NOT_SIGNED_IN.to_owned())
}

fn encode_token_form<'a>(
    mut pairs: Vec<(&str, &'a str)>,
    client_secret: Option<&'a Released>,
) -> Vec<u8> {
    if let Some(secret) = client_secret {
        pairs.push(("client_secret", secret.secret.as_str()));
    }
    form(&pairs)
}

/// Exchange an authorization `code` and PKCE `verifier` and store the issued tokens in `vault`.
pub(crate) async fn exchange_and_keep(
    vault: VaultAt<'_>,
    reach: &Reach,
    address: &Address,
    (way, client): (&Way, &Client),
    (code, verifier): (&str, &str),
) -> Result<Tokens, String> {
    let token = endpoint(&way.token, reach.destinations).ok_or(NO_WAY)?;
    let client_secret = release_client_secret(vault, way, client, "").await?;
    let exchange = encode_token_form(
        vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &client.return_to),
            ("client_id", &client.id),
            ("code_verifier", verifier),
            ("resource", address.as_str()),
        ],
        client_secret.as_ref(),
    );
    drop(client_secret);
    let wire = Wire::new(reach).map_err(|_| NOT_SIGNED_IN)?;
    let issued = match asked(&wire, token, Some((FORM_URLENCODED, exchange))).await {
        Ok((200, answer)) => issued(&answer),
        Ok((status, _)) => {
            tracing::warn!(
                issuer = %way.issuer,
                status,
                "connection sign-in token exchange was refused"
            );
            None
        }
        Err(problem) => {
            tracing::warn!(issuer = %way.issuer, ?problem, "connection sign-in token exchange failed");
            None
        }
    };
    keep(vault, address, way, issued.ok_or(NOT_SIGNED_IN)?).await
}

/// Finish the sign-in begun for the connection `id` under `root`, with the
/// whole address the person's browser came back to: exchange its code and keep
/// what the issuer hands out in the workspace's vault.
pub(crate) async fn finish(
    store: &SignInStore,
    (root, id, vault): (&Path, &str, VaultAt<'_>),
    reach: &Reach,
    address: &Address,
    (way, client): (&Way, &Client),
    returned: &str,
) -> Result<Tokens, String> {
    let begun = store
        .begun
        .take_at(
            &(root.to_path_buf(), id.to_owned()),
            tilo_clock::unix_now_ms(),
        )
        .ok_or(BEGIN_AGAIN)?;
    let came_back = Url::parse(returned).map_err(|_| BEGIN_AGAIN)?;
    let expected = Url::parse(&client.return_to).map_err(|_| BEGIN_AGAIN)?;
    let said = |name: &str| {
        came_back
            .query_pairs()
            .find(|(said, _)| said == name)
            .map(|(_, value)| value.into_owned())
    };
    let here = came_back.scheme() == expected.scheme()
        && reached_by(&came_back) == reached_by(&expected)
        && came_back.port() == expected.port()
        && came_back.path() == expected.path();
    if !here
        || !said("state").is_some_and(|state| same_bytes(state.as_bytes(), begun.state.as_bytes()))
    {
        return Err(BEGIN_AGAIN.to_owned());
    }
    // An issuer that says who it is must be the one this was begun with.
    if said("iss").is_some_and(|issuer| !same_issuer(&issuer, &way.issuer)) {
        return Err(NOT_SIGNED_IN.to_owned());
    }
    let code = said("code")
        .filter(|_| said("error").is_none())
        .ok_or(NOT_SIGNED_IN)?;
    exchange_and_keep(
        vault,
        reach,
        address,
        (way, client),
        (&code, &begun.verifier),
    )
    .await
}

/// Validate and consume a hosted OAuth callback's state and browser-binding cookie.
pub(crate) fn take_hosted_at(
    store: &SignInStore,
    callback: HostedCallback<'_>,
    now_ms: u64,
) -> Result<HostedTaken, String> {
    if !valid_secret(callback.state) {
        return Err(BEGIN_AGAIN.to_owned());
    }
    let begun = store
        .hosted_states
        .take_at(&sha256(callback.state), now_ms)
        .ok_or(BEGIN_AGAIN)?;
    let expected_nonce_hash = begun.browser_nonce_hash.ok_or(BEGIN_AGAIN)?;
    let provided_nonce = callback
        .cookie_nonce
        .filter(|n| valid_secret(n))
        .ok_or(BEGIN_AGAIN)?;
    if !same_bytes(&expected_nonce_hash, &sha256(provided_nonce)) {
        return Err(BEGIN_AGAIN.to_owned());
    }
    if callback
        .iss
        .is_some_and(|issuer| !same_issuer(issuer, &begun.way.issuer))
    {
        return Err(NOT_SIGNED_IN.to_owned());
    }
    let action = if let Some(error) = callback.error {
        if error.is_empty() {
            return Err(NOT_SIGNED_IN.to_owned());
        }
        HostedAction::Cancelled
    } else {
        let code = callback
            .code
            .filter(|c| !c.is_empty())
            .ok_or(NOT_SIGNED_IN)?
            .to_owned();
        HostedAction::Exchange(Box::new(HostedExchange {
            address: begun.address,
            way: begun.way,
            client: begun.client,
            code,
            verifier: begun.verifier,
        }))
    };
    Ok(HostedTaken {
        person: begun.person,
        workspace: begun.workspace,
        root: begun.root,
        connection_id: begun.connection_id,
        action,
    })
}

/// What the service is shown as the connection's sign-in, handed out of
/// the workspace's `vault` for the service's own address and no other, and
/// written down there as used for `by`.
pub(crate) async fn bearer(
    vault: VaultAt<'_>,
    address: &Address,
    tokens: &Tokens,
    by: &str,
) -> Option<Released> {
    let id = ItemId::parse(&tokens.access)?;
    let at = Place::parse(address.as_str()).ok()?;
    let released = vault
        .changing(|items| items.use_as(&id, ItemKind::Key, &[at], by))
        .await;
    match released {
        Ok(released) => Some(released),
        Err(error) => {
            tracing::info!(%error, "a connection's sign-in is not in its person's vault");
            None
        }
    }
}

/// Why a sign-in was not renewed.
pub(crate) enum NotRenewed {
    /// The issuer no longer takes it: its person signs in again.
    RanOut,
    /// The issuer could not be asked now; the sign-in stays as it is.
    NotNow(Problem),
}

/// Renew the sign-in `tokens` names, at the address `way` renews it at:
/// what the issuer hands out replaces what the workspace's `vault` kept.
pub(crate) async fn renew(
    vault: VaultAt<'_>,
    reach: &Reach,
    address: &Address,
    (way, client): (&Way, &Client),
    tokens: &Tokens,
    by: &str,
) -> Result<Tokens, NotRenewed> {
    let token =
        endpoint(&way.token, reach.destinations).ok_or(NotRenewed::NotNow(Problem::NotCalled))?;
    let at = Place::parse(&way.token).map_err(|_| NotRenewed::NotNow(Problem::NotCalled))?;
    let renewal_id = tokens
        .renewal
        .as_deref()
        .and_then(ItemId::parse)
        .ok_or(NotRenewed::RanOut)?;
    let renewal = vault
        .changing(|items| items.use_as(&renewal_id, ItemKind::Key, &[at], by))
        .await
        .map_err(|_| NotRenewed::RanOut)?;
    let client_secret = release_client_secret(vault, way, client, by)
        .await
        .map_err(|_| NotRenewed::RanOut)?;
    let wire = Wire::new(reach).map_err(NotRenewed::NotNow)?;
    let asking = encode_token_form(
        vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", renewal.secret.as_str()),
            ("client_id", &client.id),
            ("resource", address.as_str()),
        ],
        client_secret.as_ref(),
    );
    drop((client_secret, renewal));
    let answer = asked(&wire, token, Some((FORM_URLENCODED, asking)))
        .await
        .map_err(NotRenewed::NotNow)?;
    let issued = match &answer {
        (200, answer) => issued(answer).ok_or(NotRenewed::RanOut)?,
        (400 | 401 | 403, _) => return Err(NotRenewed::RanOut),
        _ => return Err(NotRenewed::NotNow(Problem::TurnedAway)),
    };
    // An issuer that hands out no new renewal keeps the one it had.
    let kept_renewal = issued.renewal.is_none();
    let mut renewed = keep(vault, address, way, issued)
        .await
        .map_err(|_| NotRenewed::NotNow(Problem::NoAnswer))?;
    let mut over = tokens.clone();
    if kept_renewal {
        renewed.renewal = over.renewal.take();
    }
    forget(vault, &over).await;
    Ok(renewed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key and its proof read as the flow's own examples do, and a form
    /// is spelled as a token endpoint reads it.
    #[test]
    fn a_proof_key_and_a_form_are_spelled_as_the_flow_spells_them() {
        // RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            base64url(&Sha256::digest(verifier.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(unguessable().len(), 43);
        assert_ne!(unguessable(), unguessable());
        assert_eq!(
            String::from_utf8(form(&[
                ("grant_type", "authorization_code"),
                ("code", "a b&c=d/é")
            ]))
            .unwrap(),
            "grant_type=authorization_code&code=a%20b%26c%3Dd%2F%C3%A9"
        );
        assert!(
            same_bytes(b"abc", b"abc")
                && !same_bytes(b"abc", b"abd")
                && !same_bytes(b"abc", b"abcd")
        );
    }

    /// What a service says of where to sign in is read by name, and a
    /// description of another service is not this one's.
    #[test]
    fn what_a_service_says_of_its_sign_in_is_read_strictly() {
        let challenge = "Bearer realm=\"orchard\", resource_metadata=\"https://orchard.example/.well-known/oauth-protected-resource/mcp\", scope=\"trees:read\"";
        assert_eq!(
            challenged(challenge, "resource_metadata").as_deref(),
            Some("https://orchard.example/.well-known/oauth-protected-resource/mcp")
        );
        assert_eq!(
            challenged(challenge, "scope").as_deref(),
            Some("trees:read")
        );
        assert_eq!(challenged(challenge, "error"), None);

        let address =
            Address::parse("https://orchard.example/mcp/v1", Destinations::Public).unwrap();
        for resource in [
            "https://orchard.example/mcp/v1",
            "https://orchard.example/mcp",
            "https://orchard.example",
            "https://orchard.example/",
        ] {
            assert!(describes(resource, &address), "{resource}");
        }
        for other in [
            "https://elsewhere.example/mcp/v1",
            "http://orchard.example/mcp/v1",
            "https://orchard.example:8443/mcp/v1",
            "https://orchard.example/mcp/v10",
            "https://orchard.example/mc",
            "https://orchard.example/mcp/v1/deeper",
            "https://orchard.example/mcp/v1?x=1",
            "not an address",
        ] {
            assert!(!describes(other, &address), "{other}");
        }
        // The place a service names for its description is taken only on
        // the service's own site.
        let elsewhere = "Bearer resource_metadata=\"https://elsewhere.example/.well-known/oauth-protected-resource\"";
        let places = described_at(&address, Some(elsewhere));
        assert!(
            places
                .iter()
                .all(|place| place.origin() == address.url().origin())
        );
    }

    #[test]
    fn issued_accepts_bearer_and_slack_authed_user_and_rejects_ok_false() {
        let standard: Map<String, Value> = serde_json::from_value(json!({
            "access_token": "tok-1",
            "token_type": "Bearer",
            "refresh_token": "ref-1",
            "expires_in": 3600
        }))
        .unwrap();
        let parsed = issued(&standard).unwrap();
        assert_eq!(parsed.access, "tok-1");
        assert_eq!(parsed.renewal.as_deref(), Some("ref-1"));
        assert!(parsed.expires_ms.is_some());

        let slack: Map<String, Value> = serde_json::from_value(json!({
            "ok": true,
            "authed_user": {
                "access_token": "xoxp-user",
                "token_type": "user"
            }
        }))
        .unwrap();
        let slack_parsed = issued(&slack).unwrap();
        assert_eq!(slack_parsed.access, "xoxp-user");

        let err: Map<String, Value> = serde_json::from_value(json!({
            "ok": false,
            "access_token": "ignored",
            "token_type": "Bearer"
        }))
        .unwrap();
        assert!(issued(&err).is_none());
    }

    #[test]
    fn bearer_token_and_client_metadata_validate_strictly() {
        assert_eq!(parse_bearer_token("  sk-123  ").unwrap(), "sk-123");
        assert!(parse_bearer_token("").is_err());
        assert!(parse_bearer_token("bad\ntoken").is_err());
        assert!(oauth_client_metadata_json("http://localhost:8080").is_err());
        let doc: Value =
            serde_json::from_str(&oauth_client_metadata_json("https://tilo.example/").unwrap())
                .unwrap();
        assert_eq!(
            doc["client_id"],
            "https://tilo.example/peer/v1/oauth/client.json"
        );
        assert_eq!(
            doc["redirect_uris"],
            json!(["https://tilo.example/peer/v1/oauth/callback"])
        );
    }

    #[test]
    fn hosted_start_ticket_is_single_use_and_binds_browser_nonce() {
        let store = SignInStore::new();
        let state = "state-token-1";
        let ticket = "start-ticket-1";
        let state_hash = sha256(state);
        let way = Way {
            issuer: "https://issuer.example".into(),
            authorize: "https://issuer.example/authorize".into(),
            token: "https://issuer.example/token".into(),
            register: None,
            scope: None,
            name: None,
            cimd_supported: false,
        };
        let address = Address::parse("https://svc.example/mcp", Destinations::Public).unwrap();
        store.hosted_states.insert_until(
            state_hash,
            HostedBegun {
                person: [7_u8; 32],
                workspace: "ws-1".into(),
                root: PathBuf::from("/tmp/ws-1"),
                connection_id: "conn-1".into(),
                address,
                way,
                client: Client {
                    id: "cid".into(),
                    return_to: "https://tilo.example/peer/v1/oauth/callback".into(),
                    secret_item: None,
                },
                verifier: "ver".into(),
                browser_nonce_hash: None,
            },
            10_000,
            1_000,
        );
        store.start_tickets.insert_until(
            sha256(ticket),
            HostedTicket {
                state_hash,
                authorize_url: "https://issuer.example/authorize?state=state-token-1".into(),
            },
            5_000,
            1_000,
        );
        let (url, nonce) = consume_start_ticket_at(&store, ticket, 2_000).unwrap();
        assert!(url.contains("state-token-1"));
        assert!(consume_start_ticket_at(&store, ticket, 2_001).is_none());
        // Wrong nonce fails and consumes state.
        let taken = take_hosted_at(
            &store,
            HostedCallback {
                state,
                cookie_nonce: Some(&nonce),
                code: None,
                iss: Some("https://issuer.example/"),
                error: Some("access_denied"),
            },
            2_500,
        )
        .unwrap();
        assert_eq!(taken.workspace, "ws-1");
        assert!(matches!(taken.action, HostedAction::Cancelled));
    }
}
