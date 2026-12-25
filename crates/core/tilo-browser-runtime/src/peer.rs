//! The page's certified peer: `tilo_session_client` behind wasm-bindgen for
//! `web/peer.mjs`, reaching the host over HTTPS only.
//!
//! The device key stays in device key (`web/device-key.mjs`): either a
//! non-extractable `WebCrypto` Ed25519 key that signs through a JavaScript
//! callback, or — where `WebCrypto` lacks Ed25519 — a seed unsealed from
//! `IndexedDB` straight into this module, which keeps it only in wasm
//! memory. Nothing here generates or holds a user root: a page that holds
//! one (`web/identity.mjs`) lends it as a signer, the same shape as
//! device key, to [`issue_device_cert`] and [`certify_with_root`].
//!
//! The peer record (certificates and the commit outbox) and the workspaces it
//! holds are kept in the profile's peer store when the page names a profile
//! ([`crate::peer_store`]), committed to `IndexedDB`.
//!
//! HTTP goes through the page's `post(path, session, body)` (its `fetch`).
//! Presence — who is here, their pointer, what their shell shows — rides the
//! workspace's live session like every other device's, kept on the session's own
//! board ([`crate::peer_sync`]) and read back as the members answer
//! ([`WasmPeer::take_live_events`]).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use collab_types::DocumentRoute;
use js_sys::{Function, Promise, Reflect, Uint8Array};
use key_group::VAULT_SECRET_APP as CHANNEL_VAULT_APP;
use serde::{Deserialize, Serialize};
use tilo_device_identity::login::{Approved, Asked};
use tilo_live::live::Track;
use tilo_live::share::{Control, Said};
use tilo_server_client::https::{HttpClient, HttpFuture};
use tilo_server_client::{Answer, AnswerFuture};
use tilo_server_client::{DeviceSigner, ServerAddress, SignError, SignFuture};
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::live::{LiveAnchor, LiveFrame, LiveResource, OpsFrame, PreviewOp};
use tilo_server_protocol::web::{PageHost, PageHostAddress};
use tilo_session_client::device::{Device, DeviceRefusal};
use tilo_session_client::{Cmd, Event, InCall, Outbox, PageShown};
use tilo_session_client::{Events, FailureKind, Link, LocalState};
use tilo_session_client::{PeerConfig, PeerFiles};
use tilo_user_identity::{DeviceCert, RevocationEntry, RevocationList, RevocationReason};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::peer_sync::{due, hear, members, release, say, set_label};
use crate::presence_value::JsPresence;
use crate::window_pages::{self, Watch};

fn is_window_event(event: &Event) -> bool {
    matches!(
        event,
        Event::LiveSession {
            track: Track::Window(..) | Track::Page(_) | Track::Share,
            ..
        }
    )
}

fn window_host(device: &str) -> Result<[u8; 32], JsError> {
    hex::decode(device)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| js_error("device must be 32 bytes of hex"))
}

/// Preserve the peer salt in a tab id when it exceeds JavaScript's safe integer range.
fn window_integer(value: u64) -> JsValue {
    if value < 1_u64 << 53 {
        #[allow(
            clippy::cast_precision_loss,
            reason = "checked JavaScript safe integer range"
        )]
        return JsValue::from_f64(value as f64);
    }
    js_sys::BigInt::from(value).into()
}

fn window_json(value: serde_json::Value) -> JsValue {
    use serde_json::Value;
    match value {
        Value::Null => JsValue::NULL,
        Value::Bool(value) => value.into(),
        Value::Number(value) => value
            .as_u64()
            .map_or_else(|| value.as_f64().unwrap_or(0.0).into(), window_integer),
        Value::String(value) => value.into(),
        Value::Array(items) => items
            .into_iter()
            .map(window_json)
            .collect::<js_sys::Array>()
            .into(),
        Value::Object(fields) => {
            let object = js_sys::Object::new();
            for (key, value) in fields {
                let _ = Reflect::set(&object, &key.into(), &window_json(value));
            }
            object.into()
        }
    }
}

fn window_event(
    out: &js_sys::Array,
    from: &[u8; 32],
    track: &str,
    tab: u64,
    sequence: u32,
    body: JsValue,
) {
    let entry = js_sys::Object::new();
    for (key, value) in [
        ("from", hex::encode(from).into()),
        ("track", track.into()),
        ("tab", window_integer(tab)),
        ("sequence", sequence.into()),
        ("body", body),
    ] {
        let _ = Reflect::set(&entry, &key.into(), &value);
    }
    out.push(&entry);
}

pub(crate) fn js_error(error: impl std::fmt::Display) -> JsError {
    JsError::new(&error.to_string())
}

/// `refusal` as the page reads it: an `Error` named `DeviceRefusal`, with the refusal's `code` and,
/// where the host gave one, its typed `refusal` (`{reason, message, next}`).
pub(crate) fn refusal_error(refusal: &DeviceRefusal) -> JsValue {
    let error = js_sys::Error::new(&refusal.message);
    error.set_name("DeviceRefusal");
    let _ = Reflect::set(&error, &"code".into(), &refusal.code.as_str().into());
    if let Some(typed) = refusal
        .refusal
        .as_ref()
        .and_then(|typed| serde_json::to_string(typed).ok())
        .and_then(|text| js_sys::JSON::parse(&text).ok())
    {
        let _ = Reflect::set(&error, &"refusal".into(), &typed);
    }
    if let Some(wait) = refusal.retry_after_ms {
        #[allow(
            clippy::cast_precision_loss,
            reason = "a wait is far below what a JavaScript number holds exactly"
        )]
        let seconds = wait as f64 / 1000.0;
        let _ = Reflect::set(&error, &"retryAfter".into(), &seconds.into());
    }
    error.into()
}

/// A refusal of a workspace's host, `wire` as it travels (an `ActionCallError`'s JSON), read as
/// every caller reads it ([`DeviceRefusal::of`]): `{code, message, refusal}` JSON, `refusal` the
/// host's typed refusal where it gave one.
///
/// # Errors
///
/// Throws for text that is no refusal of a host's.
/// The colour presence draws the identity `id` in when nothing settled
/// another one for it, as `#rrggbb`: [`collab_types::presence::user_color`],
/// the one the native desktop uses, so a page never computes a colour of its
/// own.
#[wasm_bindgen(js_name = presenceColor)]
#[must_use]
pub fn presence_color(id: &str) -> String {
    let (r, g, b) = collab_types::presence::user_color(id);
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[wasm_bindgen(js_name = hostRefusal)]
pub fn host_refusal(wire: &str) -> Result<String, JsError> {
    let error: tilo_actions::remote::ActionCallError =
        serde_json::from_str(wire).map_err(js_error)?;
    serde_json::to_string(&DeviceRefusal::of(&error)).map_err(js_error)
}

/// The changes this tab's device signs for `request`, a call a page's host ran for its person
/// and was answered `facts` for, as JSON: the host asks again with them. Signed only when the
/// change named is the one `request` asks for
/// ([`tilo_peer_state::asked_signing::signed_changes`]), with `deviceKey` under the certificate
/// the browser kept for it (`certificate`, `{cert, ...}` as issued).
///
/// # Errors
///
/// Throws for a malformed argument or key, and a change the device does not sign.
#[wasm_bindgen(js_name = signAskedChange)]
pub async fn sign_asked_change(
    request: String,
    facts: String,
    certificate: String,
    device_key: JsValue,
) -> Result<String, JsError> {
    #[derive(Deserialize)]
    struct Kept {
        cert: DeviceCert,
    }
    let request = serde_json::from_str(&request).map_err(js_error)?;
    let facts = serde_json::from_str(&facts).map_err(js_error)?;
    let Kept { cert } = serde_json::from_str(&certificate).map_err(js_error)?;
    let signer = PageSigner::from_js(&device_key)?;
    let now = tilo_clock::unix_now_ns();
    tilo_peer_state::asked_signing::signed_changes(&request, &facts, (&cert, &signer), now)
        .await
        .map(|changes| changes.to_string())
        .map_err(js_error)
}

/// The page store without a surface; a desktop surface; its asset.
fn failure_kind(surface: Option<String>, asset: Option<String>) -> FailureKind {
    match (surface, asset) {
        (None, _) => FailureKind::Storage,
        (Some(surface), None) => FailureKind::Surface(surface),
        (Some(surface), Some(asset)) => FailureKind::Asset { surface, asset },
    }
}

/// A device signer backed by page device key.
pub(crate) enum PageSigner {
    /// `{publicKey: Uint8Array(32), sign(message): Promise<Uint8Array(64)>}`
    /// over a non-extractable `WebCrypto` key.
    WebCrypto {
        public_key: [u8; 32],
        sign: Function,
        this: JsValue,
    },
    /// A seed the page unsealed into this module; zeroized on drop by
    /// `ed25519-dalek`.
    Seed(ed25519_dalek::SigningKey),
}

impl PageSigner {
    pub(crate) fn from_js(device_key: &JsValue) -> Result<Self, JsError> {
        let seed = Reflect::get(device_key, &"seed".into()).map_err(|_| js_error("device key"))?;
        if !seed.is_undefined() && !seed.is_null() {
            let seed: [u8; 32] = Uint8Array::new(&seed)
                .to_vec()
                .try_into()
                .map_err(|_| js_error("device seed must be 32 bytes"))?;
            return Ok(Self::Seed(ed25519_dalek::SigningKey::from_bytes(&seed)));
        }
        let public_key: [u8; 32] = Uint8Array::new(
            &Reflect::get(device_key, &"publicKey".into()).map_err(|_| js_error("device key"))?,
        )
        .to_vec()
        .try_into()
        .map_err(|_| js_error("device public key must be 32 bytes"))?;
        let sign: Function = Reflect::get(device_key, &"sign".into())
            .map_err(|_| js_error("device key"))?
            .dyn_into()
            .map_err(|_| js_error("device key.sign must be a function"))?;
        Ok(Self::WebCrypto {
            public_key,
            sign,
            this: device_key.clone(),
        })
    }
}

impl DeviceSigner for PageSigner {
    fn device_public_key(&self) -> [u8; 32] {
        match self {
            Self::WebCrypto { public_key, .. } => *public_key,
            Self::Seed(key) => key.verifying_key().to_bytes(),
        }
    }

    fn sign(&self, message: Vec<u8>) -> SignFuture<'_> {
        match self {
            Self::Seed(key) => DeviceSigner::sign(key, message),
            Self::WebCrypto { sign, this, .. } => {
                let called = sign.call1(this, &Uint8Array::from(message.as_slice()).into());
                Box::pin(async move {
                    let promise: Promise = called
                        .map_err(|_| SignError("device key refused to sign".into()))?
                        .dyn_into()
                        .map_err(|_| SignError("device key.sign must return a promise".into()))?;
                    let signature = JsFuture::from(promise)
                        .await
                        .map_err(|_| SignError("device key signing failed".into()))?;
                    Uint8Array::new(&signature)
                        .to_vec()
                        .try_into()
                        .map_err(|_| SignError("signature must be 64 bytes".into()))
                })
            }
        }
    }
}

thread_local! {
    static NEXT_PEER: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
}

/// The id a page opens as: `keep` when the page it replaces let it go as
/// its session ended, else the next one. A page that certifies its device
/// again opens as the page it was, so the mounts it made keep reaching it.
fn page_id(keep: Option<u32>) -> u32 {
    match keep.filter(|keep| !crate::peer_sync::registered(*keep)) {
        Some(keep) => {
            NEXT_PEER.with(|next| {
                if next.get() <= keep {
                    next.set(keep.wrapping_add(1).max(1));
                }
            });
            keep
        }
        None => NEXT_PEER.with(|next| {
            let id = next.get();
            next.set(id.wrapping_add(1).max(1));
            id
        }),
    }
}

/// A page peer's files where the page passes its record through a save callback: the record is
/// loaded before start and saved through the callback, and every other file is held for the
/// session alone.
struct CallbackBackend {
    record: RefCell<Option<Vec<u8>>>,
    save: Function,
}

impl std::fmt::Debug for CallbackBackend {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CallbackBackend")
            .field("kept", &self.record.borrow().is_some())
            .finish_non_exhaustive()
    }
}

impl tilo_peer_state::store::Backend for CallbackBackend {
    fn read(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> {
        if path == std::path::Path::new("record") {
            return self
                .record
                .borrow()
                .clone()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound));
        }
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    }

    fn open_read(
        &self,
        path: &std::path::Path,
    ) -> std::io::Result<Box<dyn tilo_peer_state::store::ReadAt>> {
        Ok(Box::new(std::io::Cursor::new(self.read(path)?)))
    }

    fn list(&self, _: &std::path::Path) -> std::io::Result<Vec<(std::path::PathBuf, bool)>> {
        Ok(Vec::new())
    }

    fn is_dir(&self, _: &std::path::Path) -> bool {
        false
    }

    fn is_file(&self, path: &std::path::Path) -> bool {
        path == std::path::Path::new("record") && self.record.borrow().is_some()
    }

    fn create_dir_all(&self, _: &std::path::Path) -> std::io::Result<()> {
        Ok(())
    }

    fn open_append(
        &self,
        _: &std::path::Path,
    ) -> std::io::Result<Box<dyn tilo_peer_state::store::Appender>> {
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    }

    fn create(&self, path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
        self.replace(path, bytes)
    }

    fn replace(&self, path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
        if path != std::path::Path::new("record") {
            // Every other file is held for the session alone, as this page's store always kept
            // them.
            return Ok(());
        }
        self.save
            .call1(&JsValue::NULL, &Uint8Array::from(bytes).into())
            .map_err(|_| std::io::Error::other("the page store refused the write"))?;
        *self.record.borrow_mut() = Some(bytes.to_vec());
        Ok(())
    }

    fn truncate(&self, _: &std::path::Path, _: u64) -> std::io::Result<()> {
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    }

    fn rename(&self, _: &std::path::Path, _: &std::path::Path) -> std::io::Result<()> {
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    }

    fn remove(&self, path: &std::path::Path) -> std::io::Result<()> {
        if path == std::path::Path::new("record") {
            *self.record.borrow_mut() = None;
            return Ok(());
        }
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    }

    fn remove_all(&self, _: &std::path::Path) -> std::io::Result<()> {
        Ok(())
    }

    fn sync_dir(&self, _: &std::path::Path) -> std::io::Result<()> {
        Ok(())
    }
}

/// HTTP through the page: `post(path, body)` resolves to
/// `{status, body, retryAfter}` (`retryAfter` the header's text, when the answer carries one),
/// rejecting only when the host was not reached.
struct PageHttp(Function);

impl HttpClient for PageHttp {
    fn post(&self, path: &str, body: Vec<u8>) -> HttpFuture<'_> {
        let answer = self.post_answer(path, body);
        Box::pin(async move {
            let answer = answer.await?;
            Ok((answer.status, answer.body))
        })
    }

    fn post_answer(&self, path: &str, body: Vec<u8>) -> AnswerFuture<'_> {
        let called = self.0.call2(
            &JsValue::NULL,
            &path.into(),
            &Uint8Array::from(body.as_slice()).into(),
        );
        Box::pin(async move {
            let promise: Promise = called
                .map_err(|_| "post threw".to_string())?
                .dyn_into()
                .map_err(|_| "post must return a promise".to_string())?;
            let answer = JsFuture::from(promise)
                .await
                .map_err(|error| error.as_string().unwrap_or_else(|| "fetch failed".into()))?;
            let status = Reflect::get(&answer, &"status".into())
                .ok()
                .and_then(|value| value.as_f64())
                .ok_or("post answer has no status")?;
            let body =
                Reflect::get(&answer, &"body".into()).map_err(|_| "post answer has no body")?;
            let retry_after_secs = Reflect::get(&answer, &"retryAfter".into())
                .ok()
                .and_then(|value| value.as_string())
                .and_then(|value| tilo_server_client::https::retry_after(&value));
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "an HTTP status is a small positive integer"
            )]
            Ok(Answer {
                status: status as u16,
                retry_after_secs,
                body: Uint8Array::new(&body).to_vec(),
            })
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectConfig {
    cert: DeviceCert,
    #[serde(rename = "hostCert")]
    server_cert: DeviceCert,
    /// Where the server's iroh endpoint is dialled: the session and its live sessions
    /// reach it there.
    address: PageHostAddress,
    /// The person's chosen name, for history and presence; empty for none.
    #[serde(default)]
    display_name: String,
    /// The revocations this person's root signed, as the page kept them: the
    /// session announces them to its host with its certificate, so a host
    /// refuses a device of theirs from the moment each entry names.
    #[serde(default)]
    revocations: Vec<RevocationEntry>,
    /// The workspace this device enters through its entry as its session
    /// opens ([`entry_request`]), when the host has not admitted it yet.
    #[serde(default)]
    entering: Option<tilo_server_protocol::entering::Entering>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Certified<'a> {
    cert: &'a DeviceCert,
    #[serde(rename = "hostCert")]
    server_cert: &'a DeviceCert,
    /// The name the server gave the device, which the page shows for it.
    label: &'a str,
}

async fn post_decoded<T: serde::de::DeserializeOwned>(
    post: &PageHttp,
    route: &str,
    body: Vec<u8>,
) -> Result<T, JsError> {
    let path = format!("{}{route}", tilo_server_protocol::web::API_PREFIX);
    let (status, bytes) = post.post(&path, body).await.map_err(js_error)?;
    if status != 200 {
        return Err(js_error(format!("host answered {status}")));
    }
    postcard::from_bytes(&bytes).map_err(js_error)
}

/// The host at `address`, as the peer dials it.
fn dialled(address: PageHostAddress) -> ServerAddress {
    ServerAddress::published(&address.into())
}

/// What the host publishes before certification: its certificate. Resolves
/// to JSON.
#[wasm_bindgen(js_name = hostInfo)]
pub async fn server_info(post: Function) -> Result<String, JsError> {
    let info: tilo_server_protocol::web::ServerInfo =
        post_decoded(&PageHttp(post), "/host", Vec::new()).await?;
    serde_json::to_string(&PageHost::from(info)).map_err(js_error)
}

/// Whether the owner of `workspace` (its id) deleted it, as the host `post` reaches says to
/// any device that names it ([`tilo_server_client::https::workspace_deleted`]).
#[wasm_bindgen(js_name = workspaceDeleted)]
pub async fn workspace_deleted(post: Function, workspace: String) -> Result<bool, JsError> {
    tilo_server_client::https::workspace_deleted(&PageHttp(post), &workspace)
        .await
        .map_err(js_error)
}

thread_local! {
    /// The one link each host this page calls ticket actions on is reached over, by its endpoint
    /// ([`tilo_session_client::session::TicketLink`]).
    static TICKET_LINKS: std::cell::RefCell<
        std::collections::HashMap<[u8; 32], std::rc::Rc<tilo_session_client::session::TicketLink>>,
    > = std::cell::RefCell::default();
}

/// The one link this page keeps to the host whose device key is `host`, at `address`: the link
/// [`ticket_action`] asks over, and [`warm_ticket_action`] dials.
fn ticket_link(
    host: [u8; 32],
    address: &tilo_server_protocol::web::ServerAddress,
) -> std::rc::Rc<tilo_session_client::session::TicketLink> {
    TICKET_LINKS.with(|links| {
        std::rc::Rc::clone(links.borrow_mut().entry(host).or_insert_with(|| {
            std::rc::Rc::new(tilo_session_client::session::TicketLink::new(
                ServerAddress::published(address),
            ))
        }))
    })
}

/// Dial the link [`ticket_action`] asks over, asking no action, so a person's first press only
/// waits for the answer. The page calls this once its first screen is idle. A failure is quiet:
/// the press dials again.
///
/// # Errors
///
/// Throws when the host names no address to reach its actions at, or could not be dialled.
#[wasm_bindgen(js_name = warmTicketAction)]
pub async fn warm_ticket_action(post: Function) -> Result<(), JsError> {
    let info: tilo_server_protocol::web::ServerInfo =
        post_decoded(&PageHttp(post), "/host", Vec::new()).await?;
    let address = info
        .address
        .as_ref()
        .ok_or_else(|| js_error("this host names no address to reach its actions at"))?;
    ticket_link(info.server_cert.device_public_key, address)
        .warm()
        .await
        .map_err(js_error)
}

/// Call one of `tilo.device`'s ticket actions on the host `post` reaches, with `argument`
/// (JSON): `issue`, `follow` and `answer` for a ticket the page shows, `certify` to log this page
/// in with a pairing link's ticket (`ticket`), and `pending` and `approve` for a page that holds
/// its person's root to sign their tabs in (signing with the root and naming it as `user`, or
/// showing its own certificate as `as`). Resolves to `{value, device}`, the action's answer and
/// the key that asked (hex), or `{refused, device}`, the host's refusal in its own words. A
/// certify answers `{certified, hostCert}`, the certificates as JSON text. The call
/// goes over the one link the page keeps to its host's actions, in the scope a device with no
/// certificate is admitted to, signed with `deviceKey`, the key the page signs in or acts as: a
/// tab signing in is certified for exactly the key it asks with. For `certify`, `onCertifying`
/// receives that public key in hex before the call waits for approval, so both devices can
/// show the same confirmation code. A page that only shows a ticket
/// for a computer passes none, and signs with a key it makes for the call.
///
/// # Errors
///
/// Throws for an action that is no ticket's, a malformed argument or key, and a host not reached
/// or that answered nothing.
#[wasm_bindgen(js_name = ticketAction)]
#[allow(
    clippy::arc_with_non_send_sync,
    reason = "the page's signer stays on its one thread"
)]
pub async fn ticket_action(
    post: Function,
    action: String,
    argument: String,
    device_key: Option<JsValue>,
    on_certifying: Option<Function>,
) -> Result<String, JsError> {
    use tilo_device_identity::login::{
        ANSWER, APPROVE, CERTIFY, FOLLOW, ISSUE, PENDING, TICKET_LIFETIME_NS,
    };
    if !matches!(
        action.as_str(),
        ISSUE | FOLLOW | ANSWER | CERTIFY | PENDING | APPROVE
    ) {
        return Err(js_error(format!("{action} is no ticket's action")));
    }
    let mut argument: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&argument).map_err(js_error)?;
    let info: tilo_server_protocol::web::ServerInfo =
        post_decoded(&PageHttp(post), "/host", Vec::new()).await?;
    let address = info
        .address
        .as_ref()
        .ok_or_else(|| js_error("this host names no address to reach its actions at"))?;
    let signer: std::sync::Arc<dyn DeviceSigner> = match device_key {
        Some(key) if !key.is_undefined() && !key.is_null() => {
            std::sync::Arc::new(PageSigner::from_js(&key)?)
        }
        _ => {
            let mut seed = [0u8; 32];
            getrandom::fill(&mut seed).map_err(js_error)?;
            std::sync::Arc::new(ed25519_dalek::SigningKey::from_bytes(&seed))
        }
    };
    let device = signer.device_public_key();
    let device_hex = hex::encode(device);
    if action == CERTIFY {
        // Logging in with a pairing link's ticket: the ticket's secret, for the key that asks.
        if let Some(text) = argument.remove("ticket") {
            let ticket = text
                .as_str()
                .and_then(|text| tilo_device_identity::login::Ticket::parse(text).ok())
                .ok_or_else(|| js_error("this pairing link's ticket is damaged"))?;
            argument.insert("secret".to_owned(), ticket.secret_hex().into());
        }
        argument
            .entry("device_public_key")
            .or_insert_with(|| device_hex.clone().into());
        argument.entry("agent").or_insert_with(|| "".into());
        if let Some(notify) = on_certifying {
            notify
                .call1(&JsValue::UNDEFINED, &JsValue::from_str(&device_hex))
                .map_err(|_| js_error("could not show the pairing code"))?;
        }
    }
    let host = info.server_cert.device_public_key;
    let link = ticket_link(host, address);
    // A certify waits for the person's answer, for as long as the ticket lasts.
    let follow_for = std::time::Duration::from_nanos(if action == CERTIFY {
        TICKET_LIFETIME_NS
    } else {
        30_000_000_000
    });
    let answer = link
        .ask(signer, device, host, &action, argument, follow_for)
        .await
        .map_err(|refusal| js_error(refusal.to_string()))?;
    let device = device_hex;
    let answer = match answer {
        // A certificate the page keeps goes as text, so its signed times stay exact.
        Ok(value) if action == CERTIFY => {
            let answer: tilo_device_identity::login::CertifyAnswer =
                serde_json::from_value(value).map_err(js_error)?;
            serde_json::json!({
                "value": {
                    "certified": serde_json::to_string(&answer.cert).map_err(js_error)?,
                    "hostCert": serde_json::to_string(&answer.enter.server_cert).map_err(js_error)?,
                },
                "device": device,
            })
        }
        Ok(value) => serde_json::json!({ "value": value, "device": device }),
        Err(refused) => serde_json::json!({ "refused": refused, "device": device }),
    };
    Ok(answer.to_string())
}

/// The certificate the person's root (`root`, the key the page holds) signs for the tab whose
/// key is `device` (hex), listed as `label`: a browser of theirs, for a browser's lifetime, as
/// `devices#approve` takes it. Resolves to the certificate as JSON.
///
/// # Errors
///
/// Throws for a malformed key or label, and a root that did not sign.
#[wasm_bindgen(js_name = signInCertificate)]
pub async fn sign_in_certificate(
    root: JsValue,
    device: String,
    label: String,
) -> Result<String, JsError> {
    let root = PageSigner::from_js(&root)?;
    let tab = tilo_device_identity::login::Tab {
        device_public_key: device,
        label,
        key_for: None,
    };
    let mut cert = tab
        .certificate(root.device_public_key(), tilo_clock::unix_now_ns())
        .map_err(js_error)?;
    tilo_user_identity::sign_device_cert_async(&mut cert, &root)
        .await
        .map_err(js_error)?;
    serde_json::to_string(&cert).map_err(js_error)
}

pub(crate) fn device_key(text: &str) -> Result<[u8; 32], JsError> {
    hex::decode(text)
        .map_err(js_error)?
        .try_into()
        .map_err(|_| js_error("device public key must be 32 bytes"))
}

/// The key that seals the profile's channel state at rest, kept by the platform
/// secret store: the same store the session's MLS vault keeps its master key
/// in, so a page that runs the session finds its vault already open.
///
/// `namespace` names the profile and the device it belongs to.
///
/// # Errors
/// The secret store is unavailable, or the stored key is not 32 bytes.
#[wasm_bindgen(js_name = channelVault)]
pub async fn channel_vault(namespace: String) -> Result<Vec<u8>, JsError> {
    // The store answers from page memory once its secrets are loaded there; the entry page asks
    // before anything else has loaded them.
    tilo_secrets::web::mirror()
        .await
        .map_err(|error| js_error(error.to_string()))?;
    let mut candidate = [0_u8; 32];
    getrandom::fill(&mut candidate).map_err(|error| js_error(error.to_string()))?;
    let stored = tilo_secrets::web::get_or_create(
        CHANNEL_VAULT_APP,
        &format!("mls-master-{namespace}"),
        Some(&candidate),
    )
    .await
    .map_err(|error| js_error(error.to_string()))?;
    let bytes = stored.expose();
    if bytes.len() != 32 {
        return Err(js_error("the stored channel vault has the wrong length"));
    }
    Ok(bytes.to_vec())
}

/// Certify `devicePublicKeyHex` with the user root the page holds (`root`:
/// `{publicKey, sign}` from `identity.mjs`) as `role`: `browser` (a
/// member, 30 days), `node` (hosts and administers the person's workspaces,
/// admits no devices) or `session` (the session beside a node that runs
/// the person's apps and agents: a member, one year). Resolves to the
/// certificate JSON.
///
/// # Errors
///
/// Rejects for an unknown role, the root's own key, or a failed signature.
#[wasm_bindgen(js_name = issueDeviceCert)]
pub async fn issue_device_cert(
    root: JsValue,
    device_public_key_hex: String,
    label: String,
    role: String,
) -> Result<String, JsError> {
    let role = match role.as_str() {
        "browser" => tilo_server_client::certification::IssuedRole::Browser,
        "node" | "session" => tilo_server_client::certification::IssuedRole::Device,
        _ => return Err(js_error("role must be browser, node or session")),
    };
    let root = PageSigner::from_js(&root)?;
    let cert = tilo_server_client::certification::issue_device_cert(
        &root,
        device_key(&device_public_key_hex)?,
        &label,
        role,
    )
    .await
    .map_err(js_error)?;
    serde_json::to_string(&cert).map_err(js_error)
}

fn join_reply_json(reply: tilo_server_protocol::workspaces::JoinReply) -> serde_json::Value {
    use tilo_server_protocol::workspaces::JoinReply;
    match reply {
        JoinReply::Invitation {
            workspace,
            workspace_id,
            name,
            role,
            expires_at_ns,
            inviter,
            members,
            administrator,
            owner,
            wait_list,
        } => serde_json::json!({
            "kind": "invitation", "workspace": workspace, "workspaceId": workspace_id.to_string(),
            "name": name, "role": role, "expiresAtNs": expires_at_ns.to_string(),
            "members": members, "administrator": administrator, "owner": owner, "waitList": wait_list,
            "inviter": inviter.map(|inviter| serde_json::json!({
                "name": inviter.name, "userPublicKey": hex::encode(inviter.user_public_key),
            })),
        }),
        JoinReply::Admitted {
            workspace,
            workspace_id,
            name,
            role,
        } => serde_json::json!({
            "kind": "admitted", "workspace": workspace, "workspaceId": workspace_id.to_string(),
            "name": name, "role": role,
        }),
        JoinReply::Refused(reason) => serde_json::json!({"kind": "refused", "reason": reason}),
    }
}

fn request_id(text: &str) -> Result<[u8; 32], JsError> {
    hex::decode(text)
        .map_err(js_error)?
        .try_into()
        .map_err(|_| js_error("request id must be 32 bytes"))
}

/// The invitation a link's `secret` names, as the page takes it: the
/// invitation `workspace` keeps at the host `host` (its web origin), asked of
/// that host by the secret a short link carries. An invitation's own text is
/// answered as it came, so every link joins the same way. Resolves to the
/// invitation's text, as [`inspect_invitation`] and [`invitation_entry`] take
/// it.
///
/// # Errors
///
/// The host could not be reached, or keeps no invitation under the secret
/// any more: spent, lapsed or taken back.
#[wasm_bindgen(js_name = openInvitation)]
pub async fn open_invitation(
    host: String,
    workspace: String,
    secret: String,
) -> Result<String, JsError> {
    tilo_workspace_directory::kept_invitation(&host, &workspace, &secret)
        .await
        .map_err(js_error)
}

/// What `invitation` (the signed invitation's bytes) offers at the host
/// `post` reaches: `{kind: 'invitation', workspace, workspaceId, name, role,
/// administrator, expiresAtNs}`, or `{kind: 'refused', reason}`. Resolves
/// to JSON. `administrator` says the invitation also makes its holder an
/// administrator, read from its own signed layout: the host it admits into
/// checks it whole.
#[wasm_bindgen(js_name = inspectInvitation)]
pub async fn inspect_invitation(post: Function, invitation: Vec<u8>) -> Result<String, JsError> {
    let reply = tilo_server_client::https::invitation(&PageHttp(post), &invitation)
        .await
        .map_err(js_error)?;
    let mut answer = join_reply_json(reply);
    if let Some(fields) = answer.as_object_mut()
        && fields.get("kind").and_then(serde_json::Value::as_str) == Some("invitation")
    {
        fields.insert(
            "administrator".into(),
            tilo_workspace_join::makes_administrator(&invitation).into(),
        );
    }
    Ok(answer.to_string())
}

/// Which certificate the page's session starts with as it comes back to the host whose own
/// certificate is `hostCert` (JSON), through the one rule every device keeps
/// ([`tilo_session_client::device::reconnecting`]): `kept` is the `{cert, hostCert}` this device
/// kept, `admitted` the one an entry just admitted it under, and `withRoot` whether the page holds
/// the person's root to certify anew. Answers `admitted`, `adopt-host`, `kept`, `certify` or
/// `host-changed`. Kept text that is no certificate is no certificate kept.
///
/// # Errors
///
/// Throws for a host certificate that is none, or an admitted certificate that is none.
#[wasm_bindgen(js_name = reconnectCertificate)]
pub fn reconnect_certificate(
    kept: Option<String>,
    admitted: Option<String>,
    server_cert: &str,
    with_root: bool,
) -> Result<String, JsError> {
    use tilo_session_client::device::{Held, reconnecting};
    let host: DeviceCert = serde_json::from_str(server_cert).map_err(js_error)?;
    let kept: Option<Held> = kept.and_then(|text| serde_json::from_str(&text).ok());
    let admitted: Option<Held> = admitted
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(js_error)?;
    let answer = reconnecting(
        kept.as_ref(),
        admitted.as_ref(),
        &host,
        with_root,
        tilo_clock::unix_now_ns(),
    );
    serde_json::to_value(answer)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| js_error("the answer has no name"))
}

/// What a page says as it enters a workspace ([`entry_request`], [`invitation_entry`]): the
/// certificate this device holds (`{cert, hostCert}` as the page keeps it, or as pairing certified
/// it), the label a certificate made now carries, the name the workspace's people see, and the
/// pre-admission's one-time token an invitation was issued under.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accepting {
    #[serde(default)]
    held: Option<String>,
    label: String,
    name: String,
    #[serde(default)]
    admission_token: Option<String>,
}

/// What this page's device (`device key`) enters the workspace `invitation` (its signed bytes)
/// admits into with, on the host whose certificate is `hostCert` (JSON), through the one entry
/// every device takes ([`tilo_session_client::device::invitation_entry`]): the certificate it enters
/// under (the one it holds from that host where it still serves, else one the person's root
/// `root` certifies now) and the entry the session it starts asks for as it opens, carrying the
/// invitation and `options.admissionToken`. `options` is [`Accepting`] JSON. Resolves to
/// `{certificate: {cert, hostCert}, entering}` JSON; [`WasmPeer::start`] takes both, and the
/// host's answer arrives in the session's snapshot (`entry`).
///
/// # Errors
///
/// Rejects with an `Error` named `DeviceRefusal` whose `code` is `no_certificate`, or
/// `not_admitted` for an invitation that names no workspace.
#[wasm_bindgen(js_name = invitationEntry)]
pub async fn invitation_entry(
    server_cert: String,
    invitation: Vec<u8>,
    device_key: JsValue,
    root: JsValue,
    options: String,
) -> Result<String, JsValue> {
    use tilo_session_client::device::{Entering, Held};
    let options: Accepting = serde_json::from_str(&options).map_err(js_error)?;
    let held: Option<Held> = options
        .held
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(js_error)?;
    let server_cert: DeviceCert = serde_json::from_str(&server_cert).map_err(js_error)?;
    let device = PageSigner::from_js(&device_key)?;
    let root = if root.is_undefined() || root.is_null() {
        None
    } else {
        Some(PageSigner::from_js(&root)?)
    };
    let (cert, entering) = tilo_session_client::device::invitation_entry(
        &server_cert,
        &invitation,
        &device,
        Entering {
            held: held.as_ref(),
            root: root.as_ref().map(|root| root as &dyn DeviceSigner),
            label: &options.label,
            name: &options.name,
            token: options.admission_token.as_deref().map(str::as_bytes),
        },
    )
    .await
    .map_err(|refusal| refusal_error(&refusal))?;
    Ok(serde_json::json!({
        "certificate": {"cert": cert, "hostCert": server_cert},
        "entering": entering,
    })
    .to_string())
}

/// What this page's device (`device key`) enters `workspace` through its entry with, on the host whose
/// certificate is `hostCert` (JSON), through the one entry every device takes
/// ([`tilo_session_client::device::entry_request`]): the certificate it enters under (the one it holds
/// from that host where it still serves, else one the person's root `root` certifies now) and the
/// entry the session it starts asks for as it opens. `options` is [`Accepting`] JSON. Resolves to
/// `{certificate: {cert, hostCert}, entering}` JSON; [`WasmPeer::start`] takes both, and the host's
/// answer arrives in the session's snapshot (`entry`).
///
/// # Errors
///
/// Rejects with an `Error` named `DeviceRefusal` whose `code` is `no_certificate`.
#[wasm_bindgen(js_name = entryRequest)]
pub async fn entry_request(
    server_cert: String,
    workspace: String,
    device_key: JsValue,
    root: JsValue,
    options: String,
) -> Result<String, JsValue> {
    use tilo_session_client::device::{Entering, Held};
    let options: Accepting = serde_json::from_str(&options).map_err(js_error)?;
    let held: Option<Held> = options
        .held
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(js_error)?;
    let server_cert: DeviceCert = serde_json::from_str(&server_cert).map_err(js_error)?;
    let device = PageSigner::from_js(&device_key)?;
    let root = if root.is_undefined() || root.is_null() {
        None
    } else {
        Some(PageSigner::from_js(&root)?)
    };
    let (cert, entering) = tilo_session_client::device::entry_request(
        &server_cert,
        &workspace,
        &device,
        Entering {
            held: held.as_ref(),
            root: root.as_ref().map(|root| root as &dyn DeviceSigner),
            label: &options.label,
            name: &options.name,
            token: None,
        },
    )
    .await
    .map_err(|refusal| refusal_error(&refusal))?;
    Ok(serde_json::json!({
        "certificate": {"cert": cert, "hostCert": server_cert},
        "entering": entering,
    })
    .to_string())
}

/// The canonical encoding of a certificate (JSON in): what a native device
/// keeps on disk.
#[wasm_bindgen(js_name = deviceCertCanonical)]
pub fn device_cert_canonical(cert_json: &str) -> Result<Vec<u8>, JsError> {
    let cert: DeviceCert = serde_json::from_str(cert_json).map_err(js_error)?;
    tilo_user_identity::canonical::canonical_bytes(&cert).map_err(js_error)
}

/// Certify this page's device key (`device key`) with the user root the page
/// holds, for the host whose certificate the page's own `hostInfo` named
/// (`host_cert`, JSON), which must be a host of that root. Resolves to
/// `{cert, hostCert, label}` JSON, what [`WasmPeer::start`] takes.
#[wasm_bindgen(js_name = certifyWithRoot)]
pub async fn certify_with_root(
    root: JsValue,
    device_key: JsValue,
    label: String,
    host_cert: String,
) -> Result<String, JsError> {
    let root = PageSigner::from_js(&root)?;
    let signer = PageSigner::from_js(&device_key)?;
    let server_cert: DeviceCert = serde_json::from_str(&host_cert).map_err(js_error)?;
    let (cert, server_cert) =
        tilo_server_client::certification::certify_with_root(&root, &signer, &label, &server_cert)
            .await
            .map_err(js_error)?;
    serde_json::to_string(&Certified {
        cert: &cert,
        server_cert: &server_cert,
        label: &label,
    })
    .map_err(js_error)
}

/// Revoke `keyHex`, a device key of this person's, with the root the page
/// holds (`root`): resolves to the root-signed revocation as JSON, which the
/// page keeps beside the person. It
/// is announced to every session of theirs at once, so their hosts refuse
/// what the key signs from now on and keep valid what it signed before.
/// `reason` is why: `retired`, `lost`, `stolen` or `compromised`.
#[wasm_bindgen(js_name = revokeDevice)]
pub async fn revoke_device(
    root: JsValue,
    key_hex: String,
    reason: String,
) -> Result<String, JsError> {
    let root = PageSigner::from_js(&root)?;
    let reason = match reason.as_str() {
        "retired" => RevocationReason::Retired,
        "lost" => RevocationReason::Lost,
        "stolen" => RevocationReason::Stolen,
        "compromised" => RevocationReason::Compromised,
        _ => {
            return Err(JsError::new(
                "a device's access ends as retired, lost, stolen or compromised",
            ));
        }
    };
    let entry = tilo_server_client::revoke_device(
        &root,
        device_key(&key_hex)?,
        tilo_clock::unix_now_ns(),
        reason,
    )
    .await
    .map_err(js_error)?;
    for handle in crate::peer_sync::handles_of(&hex::encode(entry.user_public_key)) {
        handle.send(Cmd::Revoke(entry.clone())).map_err(js_error)?;
    }
    serde_json::to_string(&entry).map_err(js_error)
}

// ---- Previews: what a member's editor shows before the change lands -----

/// One record a live event names, as its wire carries it.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct JsRecord {
    pub(crate) app: String,
    pub(crate) record: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum JsPreviewOp {
    Insert { at: String, text: String },
    Delete { at: String, len: u32 },
}

fn record_to_js(record: LiveResource) -> JsRecord {
    JsRecord {
        app: record.app,
        record: record.record,
    }
}

fn record_from_js(record: JsRecord) -> LiveResource {
    LiveResource {
        app: record.app,
        record: record.record,
    }
}

fn anchor(text: &str) -> Result<LiveAnchor, JsError> {
    Ok(LiveAnchor {
        cursor: hex::decode(text).map_err(js_error)?,
    })
}

fn ops_to_js(ops: Vec<PreviewOp>) -> Vec<JsPreviewOp> {
    ops.into_iter()
        .map(|op| match op {
            PreviewOp::Insert { at, text } => JsPreviewOp::Insert {
                at: hex::encode(at.cursor),
                text,
            },
            PreviewOp::Delete { at, len } => JsPreviewOp::Delete {
                at: hex::encode(at.cursor),
                len,
            },
        })
        .collect()
}

fn ops_from_js(ops: Vec<JsPreviewOp>) -> Result<Vec<PreviewOp>, JsError> {
    ops.into_iter()
        .map(|op| {
            Ok(match op {
                JsPreviewOp::Insert { at, text } => PreviewOp::Insert {
                    at: anchor(&at)?,
                    text,
                },
                JsPreviewOp::Delete { at, len } => PreviewOp::Delete {
                    at: anchor(&at)?,
                    len,
                },
            })
        })
        .collect()
}

pub(crate) fn workspace_id(text: &str) -> Result<WorkspaceId, JsError> {
    tilo_server_protocol::WorkspaceId::parse(text).ok_or_else(|| js_error("not a workspace uuid"))
}

/// One live (non-presence) message another member published.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum JsLiveEvent {
    Preview {
        publisher: String,
        record: JsRecord,
        seq: u64,
        ops: Vec<JsPreviewOp>,
    },
    PreviewEnd {
        publisher: String,
        record: JsRecord,
    },
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum JsDurable {
    Durable { record: JsRecord },
}

/// Encode preview operations (JSON array) for a record (JSON).
///
/// # Errors
///
/// Throws for operations outside the wire bounds.
fn encode_live_preview(record_json: &str, seq: u64, ops_json: &str) -> Result<Vec<u8>, JsError> {
    let record = record_from_js(serde_json::from_str(record_json).map_err(js_error)?);
    let ops = ops_from_js(serde_json::from_str(ops_json).map_err(js_error)?)?;
    LiveFrame::Ops(OpsFrame::Preview { seq, record, ops })
        .encode()
        .map_err(js_error)
}

/// Encode the end of this device's previews for a record (JSON).
///
/// # Errors
///
/// Throws for a malformed record.
fn encode_live_preview_end(record_json: &str) -> Result<Vec<u8>, JsError> {
    let record = record_from_js(serde_json::from_str(record_json).map_err(js_error)?);
    LiveFrame::Ops(OpsFrame::End { record })
        .encode()
        .map_err(js_error)
}

#[path = "peer_js_state.rs"]
mod js_state;
use crate::peer_revocation::RevocationState;
use js_state::{
    JsVoiceEvent, JsWanted, is_durable, is_live, is_voice, js_channels, js_layer, js_source,
    layer_of_name, own_revocations, source_of_name, workspace_of,
};

/// A running certified peer.
#[wasm_bindgen]
pub struct WasmPeer {
    id: u32,
    device_key: [u8; 32],
    /// This tab's device signer, as the session signs: what approves a computer a ticket named.
    signer: Arc<dyn DeviceSigner>,
    /// This tab's device certificate, signed by the person's root: the approver of a computer.
    own_cert: DeviceCert,
    /// The verified admission this page can answer once.
    agent_question: std::cell::Cell<Option<(WorkspaceId, [u8; 32], tilo_actions::InvocationId)>>,
    pub(crate) handle: Link,
    /// This page's device in its person's workspaces, over the same session: how it enters them.
    device: Device,
    durable_events: Events,
    live_events: Events,
    voice_events: Events,
    window_events: Events,
    /// The selector belongs to this peer, never to the page the person visits next.
    window_scope: std::cell::Cell<Option<WorkspaceId>>,
    window_page: RefCell<Option<Watch>>,
    /// Joined workspaces by workspace, to name them in call events.
    voice_workspaces: RefCell<std::collections::HashMap<WorkspaceId, String>>,
    listeners: Rc<RefCell<Vec<Function>>>,
    /// The workspace the person takes part in through this page, once joined
    /// as a person: the one that names them.
    speaking_workspace: RefCell<Option<String>>,
    /// Latched revocation state: closes the handle and halts retries once revoked.
    revocation: RevocationState,
}

/// Where a page's peer keeps its record: the profile `namespace`'s peer store, sealed under
/// its `channelVault`; else the stored `record` bytes, saved through `save`.
#[allow(
    clippy::arc_with_non_send_sync,
    reason = "the session takes shared handles; in the page they stay on its one thread"
)]
fn peer_store(
    namespace: Option<String>,
    record: Option<Vec<u8>>,
    save: Option<Function>,
    channel_vault: Option<&[u8]>,
    user: &[u8; 32],
) -> Result<PeerFiles, JsError> {
    if let Some(namespace) = namespace {
        let channel_vault: [u8; 32] = channel_vault
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| js_error("a profile peer needs its 32-byte channel vault"))?;
        return crate::peer_store::peer_store(&namespace, user, channel_vault);
    }
    let save = save.ok_or_else(|| js_error("a peer needs a namespace or a save callback"))?;
    Ok(PeerFiles::for_session(
        Arc::new(CallbackBackend {
            record: RefCell::new(record),
            save,
        }),
        "",
    ))
}

/// Tell the server of `workspace` its member, the page's person, goes by `name` from now on, the
/// name they gave themselves: asked only when they give one, never with one the page drew.
fn set_member_name(handle: &Link, workspace: &str, name: &str) {
    if name.trim().is_empty() {
        return;
    }
    let request = tilo_server_protocol::workspaces::WorkspacesRequest::Name {
        workspace: workspace.to_owned(),
        name: name.to_owned(),
    };
    let _ = handle.ask_workspaces(request);
}

impl WasmPeer {
    /// An absent or unreadable grant withdraws the offer. Only device keys admitted
    /// by this workspace can own a window in it.
    fn page_offers(&self, workspace: &str) -> Vec<window_pages::Offer> {
        if self.revocation.ensure_active().is_err() {
            return Vec::new();
        }
        let Ok(policy) = self.handle.engine().policy(workspace) else {
            return Vec::new();
        };
        if policy.everyone.is_empty() {
            return Vec::new();
        }
        window_pages::offers(&policy, &self.handle.status(), tilo_clock::unix_now())
    }

    /// The web viewer shows one window. Other, picture-only clients of showWindows
    /// can ask for several windows on a track as before.
    fn select_window_page(&self, workspace: &str, shown: &[PageShown]) {
        let selection = match shown {
            [one] => match one.tabs.as_slice() {
                [tab] => Some((one.device, *tab)),
                _ => None,
            },
            _ => None,
        };
        let mut active = self.window_page.borrow_mut();
        if let Some((host, tab)) = selection {
            let offers = self.page_offers(workspace);
            if active.as_ref().is_some_and(|watch| {
                watch.matches(workspace, &host, tab) && watch.admitted(&offers)
            }) {
                return;
            }
            if let Some(watch) = Watch::select(workspace, host, tab, &offers) {
                // Discard anything queued before the person began this watch.
                drop(self.window_events.drain());
                *active = Some(watch);
                return;
            }
        }
        *active = None;
    }

    /// Ask the host `request`, and resolve to its answer.
    pub(crate) async fn workspaces_request(
        &self,
        request: tilo_server_protocol::workspaces::WorkspacesRequest,
    ) -> Result<tilo_server_protocol::workspaces::WorkspacesReply, JsError> {
        self.handle
            .ask_workspaces(request)
            .map_err(js_error)?
            .await
            .map_err(|_| js_error("peer session closed"))?
            .map_err(js_error)
    }

    /// Bind private actions to the computer this person paired. Recheck
    /// membership for each request, including requests after a reconnect.
    pub(crate) fn own_computer(
        &self,
        workspace: &str,
        computer: [u8; 32],
    ) -> Result<[u8; 32], JsError> {
        let person = hex::encode(self.own_cert.user_public_key);
        if self
            .handle
            .workspace_devices(workspace)
            .get(&hex::encode(computer))
            != Some(&person)
        {
            return Err(js_error("Your computer hasn’t joined this workspace yet."));
        }
        Ok(computer)
    }

    async fn agent_request(
        &self,
        workspace: WorkspaceId,
        computer: [u8; 32],
        request: tilo_actions::remote::InvokeRequest,
    ) -> Result<Option<serde_json::Value>, JsError> {
        use tilo_actions::remote::{Caller, ReceiptStatus};
        self.revocation.ensure_active().map_err(js_error)?;
        let person = hex::encode(self.own_cert.user_public_key);
        self.own_computer(&workspace.to_string(), computer)?;
        // The current workspace tells us which computer joined. The program's
        // question and its answer belong to the person's own workspace, even
        // when the computer keeps no local copy of the one on screen.
        let own = WorkspaceId::from(collab_types::person_workspace(
            &self.own_cert.user_public_key,
        ));
        let api = crate::peer_sync::actions_to(self.id, own, Some(computer))
            .ok_or_else(|| js_error("this page holds no session"))?;
        let caller = Caller::local_person(person).in_workspace(own.to_string());
        let receipt = api
            .invoke(&caller, request)
            .await
            .ok_or_else(|| js_error("the computer did not answer"))?
            .map_err(js_error)?;
        match receipt.status {
            ReceiptStatus::Completed { output } => Ok(output.value),
            ReceiptStatus::Rejected { error } => Err(js_error(error)),
            ReceiptStatus::Failed { error } => Err(js_error(error.message)),
            _ => Err(js_error("the computer did not finish the request")),
        }
    }

    /// The person's workspaces as their own workspace's list record names them, joined with each
    /// workspace's membership, in the page's shape: so a page offers every workspace of theirs,
    /// not only the ones this browser's storage still remembers.
    pub(crate) async fn personal_workspaces(&self) -> Result<serde_json::Value, JsError> {
        let listed = self
            .device
            .person_workspaces(
                &tilo_server_protocol::workspaces::WorkspaceLabels::new(),
                None,
            )
            .await
            .map_err(|refusal| js_error(refusal.message))?;
        serde_json::to_value(&listed).map_err(js_error)
    }
}

#[wasm_bindgen]
impl WasmPeer {
    /// Read the next agent admission the person's computer can prove it is asking.
    ///
    /// # Errors
    /// The computer could not be reached or its answer could not be verified.
    #[wasm_bindgen(js_name = pendingAgent)]
    pub async fn pending_agent(
        &self,
        workspace: &str,
        device: &str,
    ) -> Result<Option<String>, JsError> {
        use tilo_server_protocol::agent_requests::{SignedQuestion, pending};
        let computer = device_key(device)?;
        let workspace = workspace_id(workspace)?;
        let read = tilo_actions::remote::InvokeRequest::plain(pending(), serde_json::Map::new());
        let id = read.invocation;
        let Some(value) = self.agent_request(workspace, computer, read).await? else {
            return Ok(None);
        };
        let question = serde_json::from_value::<SignedQuestion>(value)
            .map_err(js_error)?
            .verified(id, &computer)
            .ok_or_else(|| js_error("unverified agent request"))?;
        self.agent_question
            .set(Some((workspace, computer, question.record)));
        serde_json::to_string(&question).map(Some).map_err(js_error)
    }

    /// Answer exactly the question shown, once, through the normal resolve action.
    ///
    /// # Errors
    /// The record changed, or the computer did not accept the answer.
    #[wasm_bindgen(js_name = answerAgent)]
    pub async fn answer_agent(&self, record: &str, allow: bool) -> Result<(), JsError> {
        use tilo_actions::remote::{
            InvokeRequest, RemoteActionTarget, WORKSPACE_INVOCATIONS_PROVIDER, asked,
        };
        let (workspace, computer, _) = self
            .agent_question
            .get()
            .filter(|(_, _, id)| id.0.to_string() == record)
            .ok_or_else(|| js_error("this request is no longer shown"))?;
        self.agent_question.set(None);
        let target = RemoteActionTarget {
            provider: WORKSPACE_INVOCATIONS_PROVIDER.into(),
            address: tilo_actions::ActionAddress::new(record, asked::RESOLVE),
        };
        let mut args = serde_json::Map::new();
        args.insert(
            "resolution".into(),
            if allow { "approve" } else { "decline" }.into(),
        );
        if allow {
            args.insert("choice".into(), 0.into());
        }
        self.agent_request(workspace, computer, InvokeRequest::plain(target, args))
            .await?;
        Ok(())
    }

    /// Approve the computer that asked with a ticket this tab's host serves: sign the member
    /// certificate the host built for it with this tab's root (`root`), and sign the question with
    /// this tab's device key. Resolves to the [`Approved`] JSON the host checks with
    /// `check_approval` before it answers the computer.
    ///
    /// `asked` is the [`Asked`] JSON the host handed the page.
    ///
    /// # Errors
    ///
    /// The question is malformed, the root is not the person's, or a signature failed.
    #[wasm_bindgen(js_name = approveAsked)]
    pub async fn approve_asked(&self, root: JsValue, asked: String) -> Result<String, JsError> {
        let asked: Asked = serde_json::from_str(&asked).map_err(js_error)?;
        if asked.user_public_key != self.own_cert.user_public_key {
            return Err(js_error("this tab approves computers of the person it is"));
        }
        let root = PageSigner::from_js(&root)?;
        if root.device_public_key() != asked.user_public_key {
            return Err(js_error(
                "the root that signs the certificate is not the person's",
            ));
        }
        let mut cert = asked.cert.clone();
        tilo_user_identity::sign_device_cert_async(&mut cert, &root)
            .await
            .map_err(js_error)?;
        // The grant of the computer's agent key, where it asked for one, in the same yes.
        let mut agent_grant = asked.agent_grant.clone();
        if let Some(grant) = agent_grant.as_mut() {
            tilo_user_identity::sign_device_cert_async(grant, &root)
                .await
                .map_err(js_error)?;
        }
        let signature = self
            .signer
            .sign(asked.digest.to_vec())
            .await
            .map_err(|error| js_error(error.0))?;
        serde_json::to_string(&Approved {
            cert,
            approver: self.own_cert.clone(),
            signature,
            agent_grant,
        })
        .map_err(js_error)
    }

    /// Start a session. `configJson` is `{cert, hostCert}`, the device's certificate and the
    /// certificate of the host it entered through, optionally with `displayName`. With `namespace`
    /// (`{profile, device}` JSON, whose storage the page has opened) the
    /// peer record lives in that profile's peer store; otherwise `record`
    /// is the stored record bytes (or `undefined`) and `save(bytes)` writes
    /// it. `post(path, session, body)` reaches the host origin.
    /// `channelVault` (32 bytes, from [`channel_vault`]) seals the profile's
    /// channel state at rest; a peer with a namespace needs it. `keep` is the
    /// page a session that replaces another opens as, when that page certifies
    /// its device again: its mounts name the page by one id for as long as it
    /// is open, and the session under it may be replaced.
    ///
    /// # Errors
    ///
    /// Throws for a malformed configuration, device key object, namespace or
    /// channel vault, or neither a namespace nor a save callback.
    #[allow(
        clippy::arc_with_non_send_sync,
        reason = "the session takes shared handles; in the page they stay on its one thread"
    )]
    #[allow(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen receives optional JavaScript values only as owned values"
    )]
    pub fn start(
        config_json: &str,
        device_key: &JsValue,
        namespace: Option<String>,
        record: Option<Vec<u8>>,
        save: Option<Function>,
        channel_vault: Option<Vec<u8>>,
        keep: Option<u32>,
    ) -> Result<WasmPeer, JsError> {
        let config: ConnectConfig = serde_json::from_str(config_json).map_err(js_error)?;
        let signer = PageSigner::from_js(device_key)?;
        if signer.device_public_key() != config.cert.device_public_key {
            return Err(js_error(
                "device key does not hold the certified device key",
            ));
        }
        let signer: Arc<dyn DeviceSigner> = Arc::new(signer);
        let kept_signer = Arc::clone(&signer);
        let store = peer_store(
            namespace,
            record,
            save,
            channel_vault.as_deref(),
            &config.cert.user_public_key,
        )?;
        let device_key = config.cert.device_public_key;
        let reporter_cert = config.cert.clone();
        let owner_cert = config.server_cert.clone();
        let display_name = config.display_name;
        let revocations = own_revocations(config.revocations, &config.cert)?;
        let handle = tilo_session_client::start_session(
            PeerConfig {
                host: dialled(config.address),
                cert: config.cert,
                server_cert: config.server_cert,
                revocations,
                entering: config.entering,
            },
            signer,
            store,
        );
        let device = Device::of(
            handle.clone(),
            reporter_cert.clone(),
            owner_cert.clone(),
            &reporter_cert.device_label,
        );
        // A page that certifies its device again opens as the page it was, so
        // the mounts it made keep reaching it; its earlier session let the id
        // go with its registration before this one starts.
        let id = page_id(keep);
        crate::peer_sync::register(id, &handle, &reporter_cert, &owner_cert, &display_name);
        // A lobby started beside the workspace's peer does not speak for the
        // page's person.
        crate::page_person::claim(id);
        let listeners: Rc<RefCell<Vec<Function>>> = Rc::default();
        let revocation = RevocationState::new();
        let changed = Arc::new(tokio::sync::Notify::new());
        handle.on_change({
            let changed = changed.clone();
            Arc::new(move || changed.notify_one())
        });
        wasm_bindgen_futures::spawn_local({
            let listeners = Rc::downgrade(&listeners);
            let revocation = revocation.clone();
            let handle = handle.clone();
            async move {
                loop {
                    changed.notified().await;
                    revocation.observe(&handle);
                    let Some(listeners) = listeners.upgrade() else {
                        return;
                    };
                    let current = listeners.borrow().clone();
                    for listener in current {
                        let _ = listener.call0(&JsValue::NULL);
                    }
                }
            }
        });
        Ok(Self {
            id,
            device_key,
            signer: kept_signer,
            own_cert: reporter_cert,
            agent_question: std::cell::Cell::new(None),
            durable_events: handle.events_where(is_durable),
            live_events: handle.events_where(|event| is_live(event) && !is_window_event(event)),
            voice_events: handle.events_where(is_voice),
            window_events: handle.events_where(is_window_event),
            window_scope: std::cell::Cell::new(None),
            window_page: RefCell::new(None),
            voice_workspaces: RefCell::default(),
            handle,
            device,
            listeners,
            speaking_workspace: RefCell::default(),
            revocation,
        })
    }

    /// Support for the two single-send calls, independent of a particular offer.
    #[wasm_bindgen(getter, js_name = analysisFullVersion)]
    #[must_use]
    pub fn analysis_full_version(&self) -> u8 {
        use tilo_actions::remote::{person_device_context as context, person_initiative};
        if context::ANALYSIS_MAX_CALLS == 7
            && self.revocation.ensure_active().is_ok()
            && self.signer.device_public_key() == self.own_cert.device_public_key
            && [context::ANALYSIS_OFFER, context::ANALYZE_ONCE]
                .iter()
                .all(|verb| person_initiative::is_snapshot(&context::target(verb)))
        {
            context::ANALYSIS_FULL_VERSION
        } else {
            0
        }
    }

    /// A local prerequisite for the signed host check, never proof about the host.
    #[wasm_bindgen(getter, js_name = analysisNoteOrigin)]
    #[must_use]
    pub fn analysis_note_origin(&self) -> bool {
        self.analysis_full_version() != 0
    }

    /// Check this page's actual action route without sending a probe or an invocation.
    #[wasm_bindgen(js_name = analysisAdmitted)]
    #[must_use]
    pub fn analysis_admitted(&self, workspace: &str, person: &str, host: &str) -> bool {
        use tilo_actions::remote::{ActionProvider, Caller, WorkspaceState};
        let (Ok(number), Ok(device)) = (workspace_id(workspace), device_key(host)) else {
            return false;
        };
        if self.analysis_full_version() == 0
            || hex::encode(self.own_cert.user_public_key) != person
            || !crate::peer_sync::matches_scope(self.id, person, &device)
        {
            return false;
        }
        let caller = Caller::local_person(person.to_owned()).in_workspace(workspace);
        crate::peer_sync::actions_of(self.id, number)
            .and_then(|api| api.session_state(&caller))
            .is_some_and(|state| {
                matches!(
                    state.workspace,
                    WorkspaceState::Open | WorkspaceState::Serving
                )
            })
    }

    /// `PeerSnapshot` JSON.
    pub fn snapshot(&self) -> String {
        self.revocation.snapshot_json(&self.handle)
    }

    /// This page's channel state as text: whom each workspace follows, which
    /// senders may administer it, and each route's membership.
    #[wasm_bindgen(js_name = channelDiagnostics)]
    pub fn channel_diagnostics(&self) -> String {
        self.handle.status().key_state
    }

    /// Call `listener()` whenever the snapshot may have changed.
    pub fn subscribe(&self, listener: Function) {
        self.listeners.borrow_mut().push(listener);
    }

    /// Join a workspace (uuid). The page joins it once its host serves it,
    /// creating it there as `name` (the workspace's name, `Workspace` when the
    /// page knows none) unless the host has it.
    #[wasm_bindgen(js_name = joinWorkspace)]
    pub fn join_workspace(&self, workspace: &str, name: Option<String>) -> Result<(), JsError> {
        let workspace_id = workspace_id(workspace)?;
        let name = name.filter(|name| !name.trim().is_empty());
        self.handle
            .join_placed(workspace, name.as_deref().unwrap_or("Workspace"))
            .map_err(js_error)?;
        self.voice_workspaces
            .borrow_mut()
            .insert(workspace_id, workspace.to_owned());
        // The name the page shows its person by is never written into the workspace here: the
        // workspace names them by the name they gave themselves, which their server keeps
        // ([`Self::name_self`]); one the page drew from their key names nobody.
        if crate::page_person::speaks(self.id) {
            *self.speaking_workspace.borrow_mut() = Some(workspace.to_owned());
        }
        Ok(())
    }

    /// This peer in the page, for `mountDesktop({peer})`: mounts in its
    /// workspace replicate their records and desktop through it.
    #[wasm_bindgen(getter)]
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Pre-admit whoever redeems the invitation this issues and presents
    /// the token whose SHA-256 the grant names: `options` is JSON
    /// `{requestId, workspace, role, tokenSha256, label, expiresInSeconds,
    /// inviterName?}` (hex ids, `role` `viewer`/`commenter`/`editor`/
    /// `moderator`); the owner's `root` signs the grant. Resolves to the
    /// invitation's text.
    ///
    /// # Errors
    ///
    /// Rejects for malformed options, when the root does not sign, or when the
    /// host refuses.
    #[wasm_bindgen(js_name = preAdmit)]
    pub async fn pre_admit(&self, root: JsValue, options: String) -> Result<String, JsError> {
        use tilo_server_client::DeviceSigner as _;
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Options {
            request_id: String,
            workspace: String,
            role: String,
            token_sha256: String,
            label: String,
            expires_in_seconds: u64,
            inviter_name: Option<String>,
        }
        let options: Options = serde_json::from_str(&options).map_err(js_error)?;
        if options.label.trim().is_empty() {
            return Err(js_error("a pre-admission needs a label"));
        }
        let seconds = crate::workspaces::seconds(Some(options.expires_in_seconds))?;
        let root = PageSigner::from_js(&root)?;
        let now_ns = tilo_clock::unix_now_ns();
        let mut grant = tilo_server_protocol::workspaces::PreAdmission {
            workspace: options.workspace,
            role: crate::workspaces::wire_role(&options.role)?,
            token_sha256: device_key(&options.token_sha256)?,
            label: options.label,
            expires_at_ns: now_ns.saturating_add(seconds.saturating_mul(1_000_000_000)),
            owner_user_public_key: root.device_public_key(),
            signature: [0; 64],
        };
        grant.signature = root
            .sign(grant.digest().map_err(js_error)?.to_vec())
            .await
            .map_err(|error| js_error(error.0))?;
        let reply = self
            .workspaces_request(
                tilo_server_protocol::workspaces::WorkspacesRequest::PreAdmit {
                    request_id: request_id(&options.request_id)?,
                    grant,
                    inviter_name: options.inviter_name,
                },
            )
            .await?;
        crate::workspaces::invitation_text(reply)
    }

    /// Say this page's `value` of itself in `workspace` (the live layer's
    /// value, JSON: `{member, place, layout, focus, selection, pointer,
    /// chat, reaction, wave, following}`): the board keeps what changed and
    /// publishes it on its own schedule, as every device's presence goes.
    /// Resolves to when it next has something to say, in `Date.now()` ms
    /// (`0` for nothing).
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace, or a value outside the wire.
    #[wasm_bindgen(js_name = sayPresence)]
    pub fn say_presence(&self, workspace: &str, value: &str) -> Result<f64, JsError> {
        let value: JsPresence = serde_json::from_str(value).map_err(js_error)?;
        say(self.id, workspace, &value)
    }

    /// Publish what this page's board for `workspace` owes now (keepalives,
    /// repeats), and resolve when it next has something to say (`0` for
    /// nothing).
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace.
    #[wasm_bindgen(js_name = presenceDue)]
    pub fn presence_due(&self, workspace: &str) -> Result<f64, JsError> {
        due(self.id, workspace)
    }

    /// Everyone here in `workspace`, as this page's board merged their
    /// words: a JSON array of `{publisher, epoch, agent, label, activity,
    /// colour, user, device, focus, place, following, pointer, selection,
    /// chat, reaction, layout, availability, call}`, or `null` while this
    /// page takes no part there.
    #[wasm_bindgen(js_name = presenceMembers)]
    pub fn presence_members(&self, workspace: &str) -> String {
        members(self.id, workspace).map_or_else(
            || "null".into(),
            |members| serde_json::to_string(&members).unwrap_or_else(|_| "null".into()),
        )
    }

    /// Leave `workspace`: the members take this page down now.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace.
    #[wasm_bindgen(js_name = leavePresence)]
    pub fn leave_presence(&self, workspace: &str) -> Result<(), JsError> {
        crate::peer_sync::leave(self.id, workspace)
    }

    /// Publish ephemeral `ops` (JSON array of `{kind: 'insert'|'delete', at,
    /// text|len}`) for `record` (JSON) in `workspace`: the keystroke preview
    /// the members' editors show before the change lands, sealed with the
    /// record's channel keys. Resolves `false` when this device holds none.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace, record or operation, or a closed
    /// session.
    #[wasm_bindgen(js_name = publishPreview)]
    pub async fn publish_preview(
        &self,
        workspace: &str,
        record: &str,
        seq: u64,
        ops: &str,
    ) -> Result<bool, JsError> {
        let workspace_id = workspace_id(workspace)?;
        let frame = encode_live_preview(record, seq, ops)?;
        let Some(sealed) = self.seal_live(workspace.to_owned(), frame).await? else {
            return Ok(false);
        };
        self.handle
            .send(Cmd::Live(workspace_id, sealed))
            .map_err(js_error)?;
        Ok(true)
    }

    /// End this device's previews of `record` in `workspace`: the members
    /// drop the ops they have not seen land.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace or record, or a closed session.
    #[wasm_bindgen(js_name = endPreview)]
    pub async fn end_preview(&self, workspace: &str, record: &str) -> Result<(), JsError> {
        let workspace_id = workspace_id(workspace)?;
        let frame = encode_live_preview_end(record)?;
        if let Some(sealed) = self.seal_live(workspace.to_owned(), frame).await? {
            self.handle
                .send(Cmd::Live(workspace_id, sealed))
                .map_err(js_error)?;
        }
        Ok(())
    }

    /// Seal one encoded live frame of `workspace` with the channel keys of the
    /// record it names. `None` when the frame names no record or this device
    /// holds none of its keys: such a frame is never sent.
    async fn seal_live(
        &self,
        workspace: String,
        frame: Vec<u8>,
    ) -> Result<Option<Vec<u8>>, JsError> {
        let (sealed, receipt) = tilo_session_client::answer();
        self.handle
            .send(Cmd::SealLive(workspace_id(&workspace)?, frame, sealed))
            .map_err(js_error)?;
        receipt.await.map_err(|_| js_error("peer session closed"))
    }

    /// Join the call in voice channel `channel` of `workspace` (`name` what the channel is
    /// called, when the page knows): this page's presence there says it is in it, so every device
    /// of the workspace lists it in the channel, and the call's voice and pictures are the
    /// workspace's live session, which only its members open. Being in another call leaves it.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace or a page that is not started.
    #[wasm_bindgen(js_name = callJoin)]
    pub fn call_join(
        &self,
        workspace: &str,
        channel: &str,
        name: Option<String>,
    ) -> Result<(), JsError> {
        let call = InCall {
            call: collab_types::presence::CallPresence {
                channel: channel.to_owned(),
                name: name.unwrap_or_default(),
                bridge: None,
            },
            camera: false,
            screen: false,
            muted: false,
            deafened: false,
        };
        crate::peer_sync::call(self.id, workspace, Some(call))
    }

    /// Leave the call of `workspace`: this page's presence there says it is in none.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace or a page that is not started.
    #[wasm_bindgen(js_name = callLeave)]
    pub fn call_leave(&self, workspace: &str) -> Result<(), JsError> {
        crate::peer_sync::call(self.id, workspace, None)
    }

    /// Say what this page shows in its call of `workspace`: its camera (`camera`), a shared
    /// screen (`screen`), whether its microphone is off (`muted`) and whether it hears the call
    /// (`deafened`). Everyone in the workspace reads it from this page's presence. Nothing while
    /// the page is in no call there.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace or a page that is not started.
    #[wasm_bindgen(js_name = callShow)]
    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "the page's call says each of what it shows as its own flag, as its presence holds them"
    )]
    pub fn call_show(
        &self,
        workspace: &str,
        camera: bool,
        screen: bool,
        muted: bool,
        deafened: bool,
    ) -> Result<(), JsError> {
        let Some(call) = crate::peer_sync::own_call(self.id, workspace) else {
            return Ok(());
        };
        crate::peer_sync::call(
            self.id,
            workspace,
            Some(InCall {
                camera,
                screen,
                muted,
                deafened,
                ..call
            }),
        )
    }

    /// The voice channels of `workspace` anyone is in, as JSON `[{channel, name, members:
    /// [{device, user, publishes, camera, screen, muted, deafened}]}]` (`user` the person's root
    /// as hex, empty while nobody named them), this page among them while it is in a call there;
    /// `null` while the page takes no part in `workspace`.
    #[wasm_bindgen(js_name = callChannels)]
    pub fn call_channels(&self, workspace: &str) -> String {
        crate::peer_sync::channels(self.id, workspace).map_or_else(
            || "null".into(),
            |channels| {
                serde_json::to_string(&js_channels(channels)).unwrap_or_else(|_| "null".into())
            },
        )
    }

    /// What the call in `channel` lets this page's person do now, as JSON `{ended, publish,
    /// subscribe}`: an ended call or a person denied it is refused, and neither direction is
    /// open. `null` for a workspace the page is not in.
    #[wasm_bindgen(js_name = callAllows)]
    pub fn call_allows(&self, workspace: &str, channel: &str) -> String {
        crate::peer_sync::allows(self.id, workspace, channel).map_or_else(
            || "null".into(),
            |(rule, may)| {
                serde_json::json!({
                    "ended": rule.ended,
                    "publish": may.publish,
                    "subscribe": may.subscribe,
                })
                .to_string()
            },
        )
    }

    /// What the calls this page is in carry, since the last call, as a JSON array of `{kind:
    /// 'heard', workspace, from, sequence, timestamp48k, opus}` (`opus` in hex), which the app
    /// plays, `{kind: 'picture', workspace, from, source, keyframe, object}` and `{kind:
    /// 'demand', workspace, wanted, keyframes}`.
    #[wasm_bindgen(js_name = takeVoiceEvents)]
    pub fn take_voice_events(&self) -> String {
        let out: Vec<JsVoiceEvent> = self
            .voice_events
            .drain()
            .into_iter()
            .filter_map(|event| match event {
                Event::CallAudio {
                    ws: workspace_id,
                    from,
                    sequence,
                    timestamp_48k,
                    opus,
                } => Some(JsVoiceEvent::Heard {
                    workspace: workspace_of(workspace_id, &self.voice_workspaces),
                    from: hex::encode(from),
                    sequence,
                    timestamp48k: timestamp_48k,
                    opus: hex::encode(opus),
                }),
                Event::CallPicture {
                    ws: workspace_id,
                    from,
                    source,
                    keyframe,
                    object,
                } => Some(JsVoiceEvent::Picture {
                    workspace: workspace_of(workspace_id, &self.voice_workspaces),
                    from: hex::encode(from),
                    source: js_source(source),
                    keyframe,
                    object: hex::encode(object),
                }),
                Event::CallDemand {
                    ws: workspace_id,
                    wanted,
                    keyframes,
                } => {
                    let mut by_source: Vec<JsWanted> = Vec::new();
                    for (source, layer) in wanted {
                        let name = js_source(source);
                        match by_source.iter_mut().find(|entry| entry.source == name) {
                            Some(entry) => entry.layers.push(js_layer(layer)),
                            None => by_source.push(JsWanted {
                                source: name,
                                layers: vec![js_layer(layer)],
                            }),
                        }
                    }
                    Some(JsVoiceEvent::Demand {
                        workspace: workspace_of(workspace_id, &self.voice_workspaces),
                        wanted: by_source,
                        keyframes: keyframes.into_iter().map(js_source).collect(),
                    })
                }
                _ => None,
            })
            .collect();
        serde_json::to_string(&out).unwrap_or_else(|_| "[]".into())
    }

    /// Publish `frames` (JSON array of `{timestamp48k, opus}`, `opus` in hex)
    /// on `workspace`'s live session as this page's voice, in the order given:
    /// one voice object per frame, heard by every device in the call.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace or frames, or a closed session.
    #[wasm_bindgen(js_name = callAudio)]
    pub fn call_audio(&self, workspace: &str, frames: &str) -> Result<(), JsError> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Frame {
            timestamp48k: u64,
            opus: String,
        }
        let frames: Vec<Frame> = serde_json::from_str(frames).map_err(js_error)?;
        let frames: Vec<tilo_session_client::CallFrame> = frames
            .into_iter()
            .filter_map(|frame| {
                Some(tilo_session_client::CallFrame {
                    timestamp_48k: frame.timestamp48k,
                    opus: hex::decode(frame.opus).ok()?,
                })
            })
            .collect();
        self.handle
            .send(Cmd::CallAudio(workspace_id(workspace)?, frames))
            .map_err(js_error)
    }

    /// Publish `pictures` this page's camera and screen encoded on the live session
    /// of `workspace`, as JSON: `[{source, layer, sequence, keyframe,
    /// timestampUs, width, height, payload}]`, `source` and `layer` as
    /// `web/voice-video.mjs` names them and `payload` in hex. Every device
    /// showing the layer draws it.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace or picture, or a closed session.
    #[wasm_bindgen(js_name = callPictures)]
    pub fn call_pictures(&self, workspace: &str, pictures: &str) -> Result<(), JsError> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Picture {
            source: String,
            layer: String,
            sequence: u64,
            keyframe: bool,
            timestamp_us: u64,
            width: u16,
            height: u16,
            payload: String,
        }
        let pictures: Vec<Picture> = serde_json::from_str(pictures).map_err(js_error)?;
        let pictures: Vec<tilo_session_client::CallPicture> = pictures
            .into_iter()
            .filter_map(|picture| {
                Some(tilo_session_client::CallPicture {
                    source: source_of_name(&picture.source)?,
                    layer: layer_of_name(&picture.layer)?,
                    sequence: picture.sequence,
                    keyframe: picture.keyframe,
                    timestamp_us: picture.timestamp_us,
                    width: picture.width,
                    height: picture.height,
                    payload: hex::decode(picture.payload).ok()?,
                })
            })
            .collect();
        self.handle
            .send(Cmd::CallPictures(workspace_id(workspace)?, pictures))
            .map_err(js_error)
    }

    /// Show the devices' layers of `shown` on the live session of `workspace`, as
    /// JSON: `[{device, camera: [layer], screen: [layer]}]`, `device` in hex.
    /// The devices left out are no longer read, and their owners stop encoding
    /// the layers nobody shows.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace or entry, or a closed session.
    #[wasm_bindgen(js_name = callShowing)]
    pub fn call_showing(&self, workspace: &str, shown: &str) -> Result<(), JsError> {
        #[derive(serde::Deserialize)]
        struct Shown {
            device: String,
            camera: Vec<String>,
            screen: Vec<String>,
        }
        let shown: Vec<Shown> = serde_json::from_str(shown).map_err(js_error)?;
        let shown: Vec<tilo_session_client::CallShown> = shown
            .into_iter()
            .filter_map(|entry| {
                let device: [u8; 32] = hex::decode(&entry.device).ok()?.try_into().ok()?;
                Some(tilo_session_client::CallShown {
                    device,
                    camera: entry
                        .camera
                        .iter()
                        .filter_map(|layer| layer_of_name(layer))
                        .collect(),
                    screen: entry
                        .screen
                        .iter()
                        .filter_map(|layer| layer_of_name(layer))
                        .collect(),
                })
            })
            .collect();
        self.handle
            .send(Cmd::CallShowing(workspace_id(workspace)?, shown))
            .map_err(js_error)
    }

    /// Ask `device` (hex) for `source` (`camera` or `screen`) afresh on the
    /// live session of `workspace`: its next picture starts a group this page can
    /// begin decoding at.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace, device or source, or a closed
    /// session.
    #[wasm_bindgen(js_name = callPictureRestart)]
    pub fn call_picture_restart(
        &self,
        workspace: &str,
        device: &str,
        source: &str,
    ) -> Result<(), JsError> {
        let device: [u8; 32] = hex::decode(device)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| js_error("device must be 32 bytes of hex"))?;
        let source =
            source_of_name(source).ok_or_else(|| js_error("source must be camera or screen"))?;
        self.handle
            .send(Cmd::CallPictureRestart(
                workspace_id(workspace)?,
                device,
                source,
            ))
            .map_err(js_error)
    }

    /// This page's device key, hex: how the workspace names it in presence
    /// and in the members' lists.
    #[wasm_bindgen(js_name = deviceKey)]
    pub fn device_key(&self) -> String {
        hex::encode(self.device_key)
    }

    /// Why this page shows no live presence, in the words it shows in the
    /// members' place, or `null` while it has a live session: no live session could be
    /// reached.
    #[wasm_bindgen(js_name = liveNote)]
    pub fn live_note(&self) -> Option<String> {
        self.handle.live_note()
    }

    /// Browser windows this workspace currently grants its members. Listing them
    /// never subscribes to a track or sends a request to a publisher.
    #[wasm_bindgen(js_name = sharedPages)]
    pub fn shared_pages(&self, workspace: &str) -> Result<String, JsError> {
        let offers = self.page_offers(workspace);
        let mut page = self.window_page.borrow_mut();
        if page
            .as_ref()
            .is_some_and(|watch| watch.workspace == workspace && !watch.admitted(&offers))
        {
            *page = None;
        }
        serde_json::to_string(&offers).map_err(js_error)
    }

    /// Only the current watch's digest-checked image bytes. A viewer cannot use
    /// this path to ask the host to fetch an image.
    #[wasm_bindgen(js_name = windowPageImage)]
    pub fn window_page_image(&self, hash: &str) -> Option<Uint8Array> {
        self.revocation.ensure_active().ok()?;
        let page = self.window_page.borrow();
        let image = page.as_ref()?.image(hash)?;
        Some(Uint8Array::from(image.as_slice()))
    }

    /// The windows this page shows, as JSON `[{device, tabs}]`. The omitted
    /// windows are unsubscribed. Each device is a hex key and each tab a u64.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace or window list, or a closed session.
    #[wasm_bindgen(js_name = showWindows)]
    pub fn show_windows(&self, workspace: &str, shown_json: &str) -> Result<(), JsValue> {
        #[derive(Deserialize)]
        struct Shown {
            device: String,
            tabs: Vec<u64>,
        }

        let shown: Vec<Shown> = serde_json::from_str(shown_json).map_err(js_error)?;
        let shown = shown
            .into_iter()
            .map(|entry| {
                Ok(PageShown {
                    device: window_host(&entry.device)?,
                    tabs: entry.tabs,
                })
            })
            .collect::<Result<Vec<_>, JsError>>()?;
        let scope = workspace_id(workspace)?;
        self.window_scope.set((!shown.is_empty()).then_some(scope));
        self.select_window_page(workspace, &shown);
        if let Err(error) = self.handle.send(Cmd::ShowPages(scope, shown)) {
            self.window_scope.set(None);
            self.window_page.borrow_mut().take();
            return Err(js_error(error).into());
        }
        Ok(())
    }

    /// Send a viewer's share control to the device hosting the window.
    ///
    /// # Errors
    ///
    /// Throws for an invalid workspace, device key or viewer control, or a closed session.
    #[wasm_bindgen(js_name = shareControl)]
    pub fn share_control(
        &self,
        workspace: &str,
        host_hex: &str,
        control_json: &str,
    ) -> Result<(), JsValue> {
        let to = window_host(host_hex)?;
        let control: Control = serde_json::from_str(control_json).map_err(js_error)?;
        if !control.to_host() || !control.within_bounds() {
            return Err(js_error("invalid share control for a window host").into());
        }
        if let Control::Input { tab, .. } = &control
            && self
                .window_page
                .borrow()
                .as_ref()
                .is_some_and(|watch| watch.matches(workspace, &to, *tab))
        {
            return Err(js_error("a shared page is read only").into());
        }
        self.handle
            .send(Cmd::Share(
                workspace_id(workspace)?,
                vec![Said { to, control }],
            ))
            .map_err(|error| js_error(error).into())
    }

    /// Pictures, page drawings and addressed controls from the workspace on
    /// screen. A page is JSON of visible paint items, or null on a lost patch.
    /// All of a burst's updates reach the decoder before drawing it once.
    #[wasm_bindgen(js_name = takeWindowEvents)]
    pub fn take_window_events(&self) -> JsValue {
        let out = js_sys::Array::new();
        let events = self.window_events.drain();
        let Some(scope) = self.window_scope.get() else {
            return out.into();
        };
        if events.is_empty() {
            return out.into();
        }
        let mut page = self.window_page.borrow_mut();
        if page
            .as_ref()
            .is_some_and(|watch| !watch.admitted(&self.page_offers(&watch.workspace)))
        {
            *page = None;
        }
        let mut redraw = None;
        for event in events {
            let Event::LiveSession {
                ws,
                from,
                track,
                sequence,
                body,
            } = event
            else {
                continue;
            };
            if ws != scope || from == self.device_key {
                continue;
            }
            let watched = |watch: &Watch, tab| watch.host == from && watch.tab == tab;
            match track {
                Track::Page(tab) => {
                    if let Some(watch) = page.as_mut()
                        && watched(watch, tab)
                        && watch.receive(&body)
                    {
                        redraw = Some(sequence);
                    }
                }
                Track::Window(tab, _) => {
                    if !page.as_ref().is_some_and(|watch| watched(watch, tab)) {
                        window_event(
                            &out,
                            &from,
                            "window",
                            tab,
                            sequence,
                            Uint8Array::from(body.as_slice()).into(),
                        );
                    }
                }
                Track::Share => {
                    let Some(Said { to, control }) = Said::decode(&body) else {
                        continue;
                    };
                    if to != self.device_key || !control.within_bounds() {
                        continue;
                    }
                    let tab = match &control {
                        Control::Page { tab, .. } => *tab,
                        Control::Ended { tab } => {
                            if page.as_ref().is_some_and(|watch| watched(watch, *tab)) {
                                *page = None;
                            }
                            *tab
                        }
                        _ => continue,
                    };
                    if let Ok(body) = serde_json::to_value(&control) {
                        window_event(&out, &from, "share", tab, sequence, window_json(body));
                    }
                }
                _ => {}
            }
        }
        if let (Some(sequence), Some(watch)) = (redraw, page.as_ref()) {
            window_event(
                &out,
                &watch.host,
                "page",
                watch.tab,
                sequence,
                watch.drawing().map_or(JsValue::NULL, JsValue::from),
            );
        }
        out.into()
    }

    /// The members' ephemeral previews of their records since the last call,
    /// as a JSON array (`{kind: 'preview'|'previewEnd', publisher, record,
    /// seq?, ops?}`, `publisher` the publishing device's key in hex). Their
    /// presence is merged into this page's boards as it arrives, never
    /// handed on. This page's own messages are left out.
    #[wasm_bindgen(js_name = takeLiveEvents)]
    pub fn take_live_events(&self) -> String {
        let events: Vec<serde_json::Value> = self
            .live_events
            .drain()
            .into_iter()
            .filter_map(|event| match event {
                Event::LiveSession {
                    ws: workspace_id,
                    from,
                    track: Track::Presence,
                    body,
                    ..
                } if from != self.device_key => {
                    hear(self.id, workspace_id, from, &body);
                    None
                }
                Event::Live { ws: _, from, frame } if from != self.device_key => {
                    let publisher = hex::encode(from);
                    let event = match LiveFrame::decode(&frame).ok()? {
                        LiveFrame::Ops(OpsFrame::Preview { seq, record, ops }) => {
                            JsLiveEvent::Preview {
                                publisher,
                                record: record_to_js(record),
                                seq,
                                ops: ops_to_js(ops),
                            }
                        }
                        LiveFrame::Ops(OpsFrame::End { record }) => JsLiveEvent::PreviewEnd {
                            publisher,
                            record: record_to_js(record),
                        },
                        LiveFrame::Ops(OpsFrame::Semantic { .. }) => return None,
                    };
                    serde_json::to_value(event).ok()
                }
                _ => None,
            })
            .collect();
        serde_json::to_string(&events).unwrap_or_else(|_| "[]".into())
    }

    /// Records whose durable change landed since the last call, as a JSON
    /// array of `{kind: 'durable', record}`: the live layer drops their
    /// previews and snaps drags.
    #[wasm_bindgen(js_name = takeDurableEvents)]
    pub fn take_durable_events(&self) -> String {
        let out: Vec<JsDurable> = self
            .durable_events
            .drain()
            .into_iter()
            .filter_map(|event| match event {
                Event::Landed { route, .. } => Some(JsDurable::Durable {
                    record: JsRecord {
                        app: route.app_id,
                        record: route.document,
                    },
                }),
                _ => None,
            })
            .collect();
        serde_json::to_string(&out).unwrap_or_else(|_| "[]".into())
    }

    /// Ask one action of the workspace's host: `message` is a JSON `RemoteActionMessage`, `person`
    /// the person this page acts for, and the answer resolves to the JSON answer the host gave.
    /// The session carries the request there and its answer back, so the page holds no frames of
    /// its own.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace, device or message, a page with no session with a host,
    /// and a device whose answer never came.
    #[wasm_bindgen(js_name = actionMessage)]
    pub async fn action_message(
        &self,
        workspace: &str,
        person: &str,
        message: String,
        computer: Option<String>,
    ) -> Result<String, JsError> {
        use tilo_actions::remote::RemoteActionMessage as Msg;
        self.revocation.ensure_active().map_err(js_error)?;
        let number = workspace_id(workspace)?;
        let device = computer
            .as_deref()
            .map(|key| self.own_computer(workspace, device_key(key)?))
            .transpose()?;
        let api = crate::peer_sync::actions_to(self.id, number, device)
            .ok_or_else(|| js_error("this page holds no session with a host"))?;
        let caller =
            tilo_actions::remote::Caller::local_person(person.to_owned()).in_workspace(workspace);
        // Only the request goes to the session. A wait for admission must not also keep
        // the page's encoded copy of a protected argument.
        let decoded = serde_json::from_str::<Msg>(&message).map_err(js_error)?;
        drop(message);
        let reply = match decoded {
            Msg::ContentPutRequest { correlation, step } => Msg::ContentPutResponse {
                correlation,
                result: api
                    .put_step(step)
                    .await
                    .ok_or_else(|| js_error("the answer was abandoned"))?,
            },
            Msg::ContentLinkRequest { correlation, link } => Msg::ContentLinkResponse {
                correlation,
                result: api
                    .content_link(link)
                    .await
                    .ok_or_else(|| js_error("the answer was abandoned"))?,
            },
            Msg::ResourceRead {
                correlation, read, ..
            } => Msg::ResourceReading {
                correlation,
                result: api
                    .read_record(read)
                    .await
                    .ok_or_else(|| js_error("the answer was abandoned"))?,
            },
            request => {
                return tilo_session_actions::ask_decoded(&api, &caller, request)
                    .await
                    .map_err(js_error);
            }
        };
        serde_json::to_string(&reply).map_err(js_error)
    }

    /// Release a private invocation's local answer. This sends nothing. The caller of
    /// `actionMessage` may still need to cancel the work if it was accepted and remains active.
    #[wasm_bindgen(js_name = releaseAction)]
    #[must_use]
    pub fn release_action(&self, workspace: &str, invocation: &str) -> bool {
        let (Ok(number), Ok(id)) = (workspace_id(workspace), invocation.parse()) else {
            return false;
        };
        crate::peer_sync::actions_of(self.id, number).is_some_and(|api| api.release_invocation(id))
    }

    /// Moderate one of the workspace's calls as `person`: `arguments` is the JSON the
    /// workspace's `call` action takes (`operation` — start, end, restart, set-directions, deny,
    /// allow or show — the `channel`, and what the operation names). Resolves to what the call
    /// allows afterwards, `{channel, call}`.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace or arguments, a page with no session with a host, and the
    /// host's refusal (a person not granted `call`) in its own words.
    #[wasm_bindgen(js_name = moderateCall)]
    pub async fn moderate_call(
        &self,
        workspace: &str,
        person: &str,
        arguments: &str,
    ) -> Result<String, JsError> {
        use tilo_actions::remote::{
            InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionMessage, RemoteActionTarget,
        };
        let number = workspace_id(workspace)?;
        let arguments: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(arguments).map_err(js_error)?;
        let api = crate::peer_sync::actions_of(self.id, number)
            .ok_or_else(|| js_error("this page holds no session with a host"))?;
        let caller =
            tilo_actions::remote::Caller::local_person(person.to_owned()).in_workspace(workspace);
        let message = RemoteActionMessage::Invoke(InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget::workspace_governance(
                workspace,
                tilo_action_policy::roles::governance::CALL,
            ),
            argument: InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        });
        let message = serde_json::to_string(&message).map_err(js_error)?;
        let answer = tilo_session_actions::ask(&api, &caller, &message)
            .await
            .map_err(js_error)?;
        match serde_json::from_str(&answer) {
            Ok(RemoteActionMessage::Receipt(receipt)) => match receipt.status {
                ReceiptStatus::Completed { output } => Ok(output
                    .value
                    .map(|value| value.to_string())
                    .unwrap_or_default()),
                ReceiptStatus::Rejected { error } => Err(js_error(error)),
                ReceiptStatus::Failed { error } => Err(js_error(error.message)),
                status => Err(js_error(format!("the call was not moderated: {status:?}"))),
            },
            _ => Err(js_error("the host did not answer")),
        }
    }

    /// Resolves `true` once the workspace's server says a write landed in the workspace's documents
    /// ([`tilo_actions::remote::ActionProvider::changed`], a request the server holds for ten seconds
    /// at most), and `false` once `until` settles first. The wait is let go of when this
    /// resolves, so a server that never answers costs this page nothing: the session forgets a
    /// wait nobody reads any more.
    ///
    /// It says that something was written and never what: what changed is read from the server's
    /// feed of changes, which answers each caller with what it may read.
    ///
    /// # Errors
    ///
    /// Throws for a malformed workspace, a page with no session with a server, and a wait the
    /// server refused or the session could not carry, with why.
    #[wasm_bindgen(js_name = writeLanded)]
    pub async fn write_landed(&self, workspace: &str, until: Promise) -> Result<bool, JsError> {
        use std::future::Future as _;
        use std::pin::Pin;
        use std::task::Poll;
        let number = workspace_id(workspace)?;
        let api = crate::peer_sync::actions_of(self.id, number)
            .ok_or_else(|| js_error("this page holds no session with a server"))?;
        let mut landed = api.wait_for_change(tilo_actions::remote::WatchScope::Records);
        let mut over = JsFuture::from(until);
        std::future::poll_fn(move |context| {
            if let Poll::Ready(woken) = Pin::new(&mut landed).poll(context) {
                return Poll::Ready(match woken {
                    Some(Ok(())) => Ok(true),
                    Some(Err(refused)) => Err(js_error(refused)),
                    None => Ok(false),
                });
            }
            Pin::new(&mut over).poll(context).map(|_| Ok(false))
        })
        .await
    }

    /// Have this page's device in the person's own workspace on the host, asked on the session it
    /// holds there: made the first time, under an id the host chooses, answered again after, another
    /// for each `name` ([`Device::enter_own_workspace`]). This very device
    /// redeems the invitation on that session, shown to the workspace's people as `shownAs`,
    /// unless `entered(workspace)` says it is in already. `locale` is the language the page
    /// speaks, which names a workspace made for the first time. Resolves to the workspace's
    /// listing, `{workspace, workspace_id, name, generation}` JSON. `invocation` is the caller's own
    /// id for this make (a UUID the page keeps while its dialog asks again after no answer), so the
    /// next ask is answered the workspace the first made, never a second one; `null` asks under a
    /// fresh id.
    ///
    /// # Errors
    ///
    /// Rejects with an `Error` named `DeviceRefusal` whose `code` says how the host refused
    /// ([`DeviceRefusal`]: `hosts_none_for_people` for a host that keeps no workspaces of
    /// people's own) and whose `refusal` is the server's typed refusal where it gave one; a text
    /// that is no UUID is refused before the server is asked.
    #[wasm_bindgen(js_name = enterOwnWorkspace)]
    pub async fn enter_own_workspace(
        &self,
        locale: String,
        name: Option<String>,
        shown_as: String,
        entered: Function,
        invocation: Option<String>,
    ) -> Result<String, JsValue> {
        let invocation = invocation
            .map(|text| text.parse::<tilo_actions::InvocationId>().map_err(js_error))
            .transpose()?;
        let listing = self
            .device
            .enter_own_workspace(
                &locale,
                name.as_deref(),
                &shown_as,
                |id| {
                    entered
                        .call1(&JsValue::NULL, &JsValue::from_str(id))
                        .is_ok_and(|answer| answer.is_truthy())
                },
                invocation,
            )
            .await
            .map_err(|refusal| refusal_error(&refusal))?;
        serde_json::to_string(&listing).map_err(|error| js_error(error).into())
    }

    /// Have this tab's host keep its person's own workspace, as the page that keeps their root
    /// makes their identity: `root` (the unlocked identity) signs that the host keeps it, which
    /// no device of theirs can while their tabs are closed. Named in `locale` where it is made.
    /// Resolves to the workspace's listing; this tab enters it as it enters its own workspace.
    ///
    /// # Errors
    ///
    /// Rejects where `root` is not this tab's person's, or with the host's refusal.
    #[wasm_bindgen(js_name = keepPersonsWorkspace)]
    pub async fn keep_persons_workspace(
        &self,
        root: JsValue,
        locale: String,
    ) -> Result<String, JsValue> {
        use tilo_server_protocol::workspaces::{
            ROOT_HERE, ROOT_HERE_GENERATION, root_here_statement,
        };
        let root = PageSigner::from_js(&root)?;
        let person = self.own_cert.user_public_key;
        if root.device_public_key() != person {
            return Err(js_error("the root that signs is not this tab's person's").into());
        }
        // A word given later than one taken back stands again: it is the root's word of now.
        let generation = tilo_clock::unix_now_ns() / 1_000_000;
        let site = self.device.server_cert().device_public_key;
        let signature = root
            .sign(root_here_statement(&person, &site, generation))
            .await
            .map_err(|error| js_error(error.0))?;
        let arguments = serde_json::Map::from_iter([
            (ROOT_HERE.to_owned(), hex::encode(signature).into()),
            (ROOT_HERE_GENERATION.to_owned(), generation.into()),
            ("language".to_owned(), locale.into()),
        ]);
        let (listing, _) = self
            .device
            .own_workspace(arguments, tilo_actions::InvocationId::new())
            .await
            .map_err(|refusal| refusal_error(&refusal))?;
        serde_json::to_string(&listing).map_err(|error| js_error(error).into())
    }

    /// Report the page store's durability of a record (`unknown`,
    /// `pending`, `committing`, `durable`, `failed`).
    #[wasm_bindgen(js_name = setLocalState)]
    pub fn set_local_state(&self, app: &str, workspace: &str, record: &str, state: &str) {
        let state = match state {
            "pending" => LocalState::Pending,
            "committing" => LocalState::Committing,
            "durable" => LocalState::Durable,
            "failed" => LocalState::Failed,
            _ => LocalState::Unknown,
        };
        self.handle.set_local_state(
            DocumentRoute {
                app_id: app.into(),
                cluster_id: workspace.into(),
                document: record.into(),
            },
            state,
        );
    }

    /// Resolve once every published document is durable on the host.
    pub async fn flush(&self) -> Result<(), JsError> {
        self.handle
            .barrier()
            .map_err(js_error)?
            .await
            .map_err(|_| js_error("peer session closed"))?
            .map_err(js_error)
    }

    /// Reconnect now (also after a failure).
    pub fn reconnect(&self) -> Result<(), JsError> {
        self.revocation.ensure_active().map_err(js_error)?;
        self.handle.send(Cmd::Reconnect).map_err(js_error)
    }

    /// The network is back: a session waiting to reconnect tries now; a
    /// connected one stays as it is.
    #[wasm_bindgen(js_name = retryNow)]
    pub fn retry_now(&self) -> Result<(), JsError> {
        self.revocation.ensure_active().map_err(js_error)?;
        self.handle.send(Cmd::Retry).map_err(js_error)
    }

    /// Ask the host for the joined workspaces' shared state again.
    pub fn refresh(&self) -> Result<(), JsError> {
        self.revocation.ensure_active().map_err(js_error)?;
        self.handle.send(Cmd::Refresh).map_err(js_error)
    }

    /// Report a failure of the page store (no `surface`), of desktop surface
    /// `surface`, or of that surface's `asset`, with a `FailureCode`.
    ///
    /// # Errors
    ///
    /// Throws on a code the page may not report.
    #[wasm_bindgen(js_name = reportFailure)]
    pub fn report_failure(
        &self,
        surface: Option<String>,
        asset: Option<String>,
        code: &str,
        message: &str,
    ) -> Result<(), JsError> {
        self.handle
            .report_failure(failure_kind(surface, asset), code, message)
            .map_err(js_error)
    }

    /// Clear the failure `reportFailure` reported for the same kind.
    #[wasm_bindgen(js_name = clearFailure)]
    pub fn clear_failure(&self, surface: Option<String>, asset: Option<String>) {
        self.handle.clear_failure(&failure_kind(surface, asset));
    }

    /// Clear every failure of desktop surface `surface` and its assets.
    #[wasm_bindgen(js_name = clearSurface)]
    pub fn clear_surface(&self, surface: &str) {
        self.handle.clear_surface(surface);
    }

    /// The name the page shows its person by from now on, for history and presence (empty for
    /// none): the one they gave themselves, or one drawn from their key until they give one.
    #[wasm_bindgen(js_name = setDisplayName)]
    pub fn set_display_name(&self, name: &str) {
        set_label(self.id, name);
    }

    /// The person named themselves `name`: their server keeps it as theirs, with their profile,
    /// and names them by it in every workspace it keeps, this one included.
    #[wasm_bindgen(js_name = nameSelf)]
    pub fn name_self(&self, name: &str) {
        if let Some(workspace) = self.speaking_workspace.borrow().as_deref() {
            set_member_name(&self.handle, workspace, name);
        }
    }

    /// End the session. The page no longer acts as the certified user; a
    /// lobby disposed beside the workspace's peer leaves the person's identity
    /// and conversations to that one.
    pub fn dispose(&self) {
        self.window_scope.set(None);
        self.window_page.borrow_mut().take();
        self.listeners.borrow_mut().clear();
        self.handle.close();
        release(self.id);
        crate::page_person::release(self.id);
    }
}
