//! Async HTTP client for Linq Partner API v3 (`https://api.linqapp.com/api/partner/v3`).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::{Method, Request, StatusCode, header};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::encode_query;
use super::markdown::TextDecoration;

pub const DEFAULT_BASE_URL: &str = "https://api.linqapp.com/api/partner/v3";
pub const ERR_RECIPIENT_OPTED_OUT: i64 = 2024;
pub const ERR_UNSUPPORTED_MESSAGE_TYPE: i64 = 4005;

const CONNECT_WAIT: Duration = Duration::from_secs(10);
const ANSWER_WAIT: Duration = Duration::from_secs(20);
const MAX_RESPONSE_BYTES: usize = 2_097_152;

/// Bearer token wrapper that never prints or logs its value.
#[derive(Clone)]
pub struct BearerToken(Arc<str>);

impl BearerToken {
    #[must_use]
    pub fn new(raw: impl Into<String>) -> Self {
        Self(Arc::from(raw.into().trim()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for BearerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BearerToken([redacted])")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinqError {
    Transport(String),
    Api {
        status: u16,
        code: Option<i64>,
        message: String,
    },
    Decode(String),
}

impl LinqError {
    #[must_use]
    pub const fn is_opted_out(&self) -> bool {
        matches!(
            self,
            Self::Api {
                status: 403,
                code: Some(ERR_RECIPIENT_OPTED_OUT),
                ..
            }
        )
    }
}

impl fmt::Display for LinqError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(why) => write!(f, "linq transport error: {why}"),
            Self::Api {
                status,
                code: Some(code),
                message,
            } => {
                write!(f, "linq API error {status} (code {code}): {message}")
            }
            Self::Api {
                status,
                code: None,
                message,
            } => write!(f, "linq API error {status}: {message}"),
            Self::Decode(why) => write!(f, "linq decode error: {why}"),
        }
    }
}

impl std::error::Error for LinqError {}

#[derive(Clone, Debug, Deserialize)]
pub struct PhoneNumberInfo {
    pub id: String,
    pub phone_number: String,
    #[serde(default)]
    pub line_status: String,
    #[serde(default)]
    pub line_type: String,
    #[serde(default)]
    pub reputation: Option<LineReputation>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct LineReputation {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub status: String,
}

impl PhoneNumberInfo {
    #[must_use]
    pub fn reputation_state(&self) -> &str {
        match &self.reputation {
            Some(rep) if !rep.state.is_empty() => &rep.state,
            Some(rep) => &rep.status,
            None => "",
        }
    }
}

#[derive(Deserialize)]
struct PhoneNumbersList {
    #[serde(default)]
    phone_numbers: Vec<PhoneNumberInfo>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessagePart {
    Text {
        value: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        text_decorations: Vec<TextDecoration>,
    },
    Link {
        value: String,
    },
    Media {
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        attachment_id: Option<String>,
    },
    AppClip {
        value: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
    },
    #[serde(rename = "imessage_app")]
    IMessageApp {
        app: Box<IMessageAppIdentity>,
        url: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        fallback_text: Option<String>,
        layout: Box<IMessageAppLayout>,
        #[serde(skip_serializing_if = "Option::is_none")]
        interactive: Option<bool>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct IMessageAppIdentity {
    pub name: String,
    pub team_id: String,
    pub bundle_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_store_id: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct IMessageAppLayout {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subcaption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trailing_caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trailing_subcaption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_subtitle: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ExperienceAction {
    pub name: String,
    pub action: String,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
}

impl ExperienceAction {
    #[must_use]
    pub fn open_link(title: &str, subtitle: Option<&str>, button: Option<&str>, url: &str) -> Self {
        let mut params = Map::new();
        params.insert("title".into(), clip_chars(title, 64).into());
        if let Some(sub) = non_empty(subtitle) {
            params.insert("subtitle".into(), clip_chars(sub, 120).into());
        }
        if let Some(btn) = non_empty(button) {
            params.insert("button".into(), clip_chars(btn, 24).into());
        }
        params.insert("url".into(), url.into());
        Self {
            name: "link".to_owned(),
            action: "open".to_owned(),
            params,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ReplyTo {
    pub message_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_index: Option<i32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MessageContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<MessagePart>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub experience: Option<ExperienceAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<ReplyTo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

impl MessageContent {
    #[must_use]
    pub fn parts(parts: Vec<MessagePart>) -> Self {
        Self {
            parts: Some(parts),
            experience: None,
            reply_to: None,
            idempotency_key: None,
        }
    }

    #[must_use]
    pub fn experience(experience: ExperienceAction) -> Self {
        Self {
            parts: None,
            experience: Some(experience),
            reply_to: None,
            idempotency_key: None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SentMessageInfo {
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub message_id: String,
    #[serde(default)]
    pub trace_id: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CreatedPollOption {
    pub id: String,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct CreatedPoll {
    pub message_id: String,
    pub options: Vec<CreatedPollOption>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct WebhookSubscription {
    pub id: String,
    pub target_url: String,
    #[serde(default)]
    pub subscribed_events: Vec<String>,
    #[serde(default)]
    pub signing_secret: Option<String>,
    #[serde(default)]
    pub is_active: bool,
}

#[derive(Clone)]
struct BaseEndpoint {
    scheme_https: bool,
    host: String,
    port: u16,
    base_path: String,
    authority: String,
}

#[derive(Clone)]
pub struct LinqClient {
    token: BearerToken,
    endpoint: BaseEndpoint,
    tls: Arc<rustls::ClientConfig>,
}

impl LinqClient {
    /// Construct a client targeting `base_url` (plain `http://` allowed on loopback only).
    ///
    /// # Errors
    /// Returns [`LinqError::Transport`] when the base URL or TLS setup is invalid.
    pub fn new(token: BearerToken, base_url: Option<&str>) -> Result<Self, LinqError> {
        let raw = non_empty(base_url)
            .unwrap_or(DEFAULT_BASE_URL)
            .trim_end_matches('/');
        let uri: hyper::Uri = raw
            .parse()
            .map_err(|e| LinqError::Transport(format!("invalid linq base url: {e}")))?;
        let scheme_https = match uri.scheme_str().unwrap_or("") {
            "https" => true,
            "http" => false,
            _ => {
                return Err(LinqError::Transport(
                    "linq base url must use https:// (or http:// on loopback)".into(),
                ));
            }
        };
        let host = uri
            .host()
            .ok_or_else(|| LinqError::Transport("linq base url missing host".into()))?
            .to_owned();
        if !scheme_https && !is_loopback_host(&host) {
            return Err(LinqError::Transport(
                "linq base url may use plain http:// only on loopback".into(),
            ));
        }
        let port = uri
            .port_u16()
            .unwrap_or(if scheme_https { 443 } else { 80 });
        let authority = uri
            .authority()
            .map_or_else(|| format!("{host}:{port}"), |a| a.as_str().to_owned());
        let base_path = uri.path().trim_end_matches('/').to_owned();
        let tls = tilo_net::client_config()
            .map_err(|e| LinqError::Transport(format!("tls config: {e}")))?;
        Ok(Self {
            token,
            endpoint: BaseEndpoint {
                scheme_https,
                host,
                port,
                base_path,
                authority,
            },
            tls: Arc::new(tls),
        })
    }

    pub async fn list_phone_numbers(&self) -> Result<Vec<PhoneNumberInfo>, LinqError> {
        let value = self.request(Method::GET, "/phone_numbers", None).await?;
        let list: PhoneNumbersList =
            serde_json::from_value(value).map_err(|e| LinqError::Decode(e.to_string()))?;
        Ok(list.phone_numbers)
    }

    pub async fn send_message(
        &self,
        to: &str,
        from: Option<&str>,
        message: MessageContent,
        force_notify: bool,
    ) -> Result<SentMessageInfo, LinqError> {
        let mut map = Map::new();
        map.insert("to".into(), json!([to]));
        map.insert("message".into(), to_json(&message)?);
        if let Some(f) = non_empty(from) {
            map.insert("from".into(), f.into());
        }
        if force_notify {
            map.insert("force_notify".into(), true.into());
        }
        Ok(parse_sent_message(
            &self
                .request(Method::POST, "/messages", Some(&Value::Object(map)))
                .await?,
        ))
    }

    pub async fn send_to_chat(
        &self,
        chat_id: &str,
        message: MessageContent,
        force_notify: bool,
    ) -> Result<SentMessageInfo, LinqError> {
        let mut map = Map::new();
        map.insert("message".into(), to_json(&message)?);
        if force_notify {
            map.insert("force_notify".into(), true.into());
        }
        let path = format!("/chats/{}/messages", encode_query(chat_id));
        let mut info = parse_sent_message(
            &self
                .request(Method::POST, &path, Some(&Value::Object(map)))
                .await?,
        );
        if info.chat_id.is_empty() {
            chat_id.clone_into(&mut info.chat_id);
        }
        Ok(info)
    }

    pub async fn update_experience_card(
        &self,
        message_id: &str,
        experience: ExperienceAction,
        layout: IMessageAppLayout,
        fallback_text: Option<&str>,
    ) -> Result<(), LinqError> {
        let mut map = Map::new();
        map.insert("experience".into(), to_json(&experience)?);
        map.insert("layout".into(), to_json(&layout)?);
        if let Some(fb) = non_empty(fallback_text) {
            map.insert("fallback_text".into(), fb.into());
        }
        self.request(
            Method::POST,
            &format!("/messages/{}/update", encode_query(message_id)),
            Some(&Value::Object(map)),
        )
        .await
        .map(drop)
    }

    pub async fn edit_message(
        &self,
        message_id: &str,
        text: &str,
        part_index: Option<i32>,
    ) -> Result<(), LinqError> {
        let mut map = Map::new();
        map.insert("text".into(), text.into());
        if let Some(idx) = part_index {
            map.insert("part_index".into(), idx.into());
        }
        self.request(
            Method::PATCH,
            &format!("/messages/{}", encode_query(message_id)),
            Some(&Value::Object(map)),
        )
        .await
        .map(drop)
    }

    pub async fn send_poll(
        &self,
        chat_id: &str,
        options: &[String],
        idempotency_key: Option<&str>,
    ) -> Result<CreatedPoll, LinqError> {
        let mut poll = Map::new();
        poll.insert(
            "options".into(),
            options
                .iter()
                .map(|t| json!({ "text": t }))
                .collect::<Vec<_>>()
                .into(),
        );
        if let Some(key) = idempotency_key {
            poll.insert("idempotency_key".into(), key.into());
        }
        let path = format!("/chats/{}/polls", encode_query(chat_id));
        let value = self
            .request(
                Method::POST,
                &path,
                Some(&json!({ "poll": Value::Object(poll) })),
            )
            .await?;
        Ok(parse_created_poll(&value))
    }

    pub async fn set_typing(&self, chat_id: &str, active: bool) -> Result<(), LinqError> {
        let method = if active { Method::POST } else { Method::DELETE };
        self.request(
            method,
            &format!("/chats/{}/typing", encode_query(chat_id)),
            None,
        )
        .await
        .map(drop)
    }

    pub async fn mark_read(&self, chat_id: &str) -> Result<(), LinqError> {
        self.request(
            Method::POST,
            &format!("/chats/{}/read", encode_query(chat_id)),
            None,
        )
        .await
        .map(drop)
    }

    pub async fn send_reaction(
        &self,
        message_id: &str,
        reaction_type: &str,
    ) -> Result<(), LinqError> {
        let path = format!("/messages/{}/reactions", encode_query(message_id));
        self.request(
            Method::POST,
            &path,
            Some(&json!({ "operation": "add", "type": reaction_type })),
        )
        .await
        .map(drop)
    }

    pub async fn share_contact_card(&self, chat_id: &str) -> Result<(), LinqError> {
        self.request(
            Method::POST,
            &format!("/chats/{}/share_contact_card", encode_query(chat_id)),
            None,
        )
        .await
        .map(drop)
    }

    pub async fn create_webhook_subscription(
        &self,
        target_url: &str,
        events: &[&str],
        phone_numbers: &[String],
    ) -> Result<WebhookSubscription, LinqError> {
        let mut map = Map::new();
        map.insert("target_url".into(), target_url.into());
        map.insert("subscribed_events".into(), json!(events));
        if !phone_numbers.is_empty() {
            map.insert("phone_numbers".into(), json!(phone_numbers));
        }
        let value = self
            .request(
                Method::POST,
                "/webhook-subscriptions",
                Some(&Value::Object(map)),
            )
            .await?;
        serde_json::from_value(value).map_err(|e| LinqError::Decode(e.to_string()))
    }

    async fn request(
        &self,
        method: Method,
        subpath: &str,
        body: Option<&Value>,
    ) -> Result<Value, LinqError> {
        let bytes = match body {
            Some(v) => serde_json::to_vec(v).map_err(|e| LinqError::Decode(e.to_string()))?,
            None => Vec::new(),
        };
        let mut rb = Request::builder()
            .method(method)
            .uri(format!("{}{subpath}", self.endpoint.base_path))
            .header(header::HOST, &self.endpoint.authority)
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", self.token.as_str()),
            )
            .header(header::ACCEPT, "application/json");
        if body.is_some() {
            rb = rb.header(header::CONTENT_TYPE, "application/json");
        }
        let req = rb
            .body(Full::new(Bytes::from(bytes)))
            .map_err(|e| LinqError::Transport(e.to_string()))?;
        let resp = self.send_http(req).await?;
        let status = resp.status();
        let raw = tokio::time::timeout(
            ANSWER_WAIT,
            Limited::new(resp.into_body(), MAX_RESPONSE_BYTES).collect(),
        )
        .await
        .map_err(|_| LinqError::Transport("response body timed out".into()))?
        .map_err(|e| LinqError::Transport(e.to_string()))?
        .to_bytes();
        if status.is_success() {
            if raw.is_empty() || status == StatusCode::NO_CONTENT {
                return Ok(Value::Null);
            }
            return serde_json::from_slice(&raw).map_err(|e| LinqError::Decode(e.to_string()));
        }
        let (code, message) = parse_api_error(&raw);
        Err(LinqError::Api {
            status: status.as_u16(),
            code,
            message,
        })
    }

    async fn send_http(
        &self,
        request: Request<Full<Bytes>>,
    ) -> Result<hyper::Response<hyper::body::Incoming>, LinqError> {
        let tcp = tokio::time::timeout(
            CONNECT_WAIT,
            tokio::net::TcpStream::connect((self.endpoint.host.as_str(), self.endpoint.port)),
        )
        .await
        .map_err(|_| LinqError::Transport("connection timed out".into()))?
        .map_err(|e| LinqError::Transport(e.to_string()))?;
        if self.endpoint.scheme_https {
            let name = rustls::pki_types::ServerName::try_from(self.endpoint.host.clone())
                .map_err(|e| LinqError::Transport(e.to_string()))?;
            let tls = tokio::time::timeout(
                CONNECT_WAIT,
                tokio_rustls::TlsConnector::from(self.tls.clone()).connect(name, tcp),
            )
            .await
            .map_err(|_| LinqError::Transport("TLS handshake timed out".into()))?
            .map_err(|e| LinqError::Transport(e.to_string()))?;
            send_over(tls, request).await
        } else {
            send_over(tcp, request).await
        }
    }
}

async fn send_over<S>(
    stream: S,
    request: Request<Full<Bytes>>,
) -> Result<hyper::Response<hyper::body::Incoming>, LinqError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| LinqError::Transport(e.to_string()))?;
    tokio::spawn(async move {
        if let Err(error) = conn.await {
            tracing::warn!(%error, "linq HTTP connection ended");
        }
    });
    tokio::time::timeout(ANSWER_WAIT, sender.send_request(request))
        .await
        .map_err(|_| LinqError::Transport("request timed out".into()))?
        .map_err(|e| LinqError::Transport(e.to_string()))
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

fn to_json<T: Serialize>(value: &T) -> Result<Value, LinqError> {
    serde_json::to_value(value).map_err(|e| LinqError::Decode(e.to_string()))
}

fn is_loopback_host(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare.eq_ignore_ascii_case("localhost")
        || bare
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn first_str(candidates: &[Option<&Value>]) -> String {
    candidates
        .iter()
        .flatten()
        .find_map(|v| v.as_str())
        .unwrap_or_default()
        .to_owned()
}

fn parse_sent_message(v: &Value) -> SentMessageInfo {
    let msg = v.get("message").unwrap_or(v);
    SentMessageInfo {
        chat_id: first_str(&[
            v.get("chat_id"),
            v.get("chat").and_then(|c| c.get("id")),
            msg.get("chat_id"),
        ]),
        message_id: first_str(&[msg.get("id"), v.get("message_id"), v.get("id")]),
        trace_id: first_str(&[v.get("trace_id")]),
    }
}

fn parse_created_poll(v: &Value) -> CreatedPoll {
    let poll = v.get("poll").unwrap_or(v);
    let options = poll
        .get("options")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|i| {
                    tilo_failure::ignored!(
                        "skipping malformed poll option entry in Linq API response",
                        serde_json::from_value::<CreatedPollOption>(i.clone()).ok()
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    CreatedPoll {
        message_id: first_str(&[
            v.get("message_id"),
            v.get("id"),
            poll.get("message_id"),
            poll.get("id"),
        ]),
        options,
    }
}

fn parse_api_error(raw: &[u8]) -> (Option<i64>, String) {
    if let Some(v) = tilo_failure::ignored!(
        "non-JSON Linq API error body falls back to raw text",
        serde_json::from_slice::<Value>(raw).ok()
    ) {
        let err = v.get("error").unwrap_or(&v);
        let code = err
            .get("code")
            .or_else(|| v.get("code"))
            .and_then(Value::as_i64);
        let msg = first_str(&[err.get("message"), v.get("message")]);
        if !msg.is_empty() {
            return (code, msg);
        }
    }
    (None, String::from_utf8_lossy(raw).trim().to_owned())
}
