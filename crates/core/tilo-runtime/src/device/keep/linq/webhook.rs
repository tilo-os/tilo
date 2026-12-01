//! Standard Webhooks HMAC-SHA256 verification, replay/dedup guards, opt-out
//! compliance detection, and inbound event decoding for Linq Partner API v3.

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hyper::HeaderMap;
use serde::Deserialize;
use serde_json::Value;
use tilo_lock::MutexRecover as _;

/// Replay protection window recommended by Standard Webhooks & Linq docs (5 minutes).
pub const MAX_TIMESTAMP_DRIFT_SECS: i64 = 300;
const MAX_SEEN_IDS: usize = 4_096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerifyError {
    MissingHeaders,
    InvalidTimestamp,
    StaleTimestamp,
    InvalidSecret,
    BadSignature,
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::MissingHeaders => "missing Standard Webhooks headers",
            Self::InvalidTimestamp => "invalid webhook-timestamp header",
            Self::StaleTimestamp => "webhook timestamp outside 5-minute window",
            Self::InvalidSecret => "configured webhook signing secret is malformed",
            Self::BadSignature => "invalid webhook signature",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedDelivery {
    pub webhook_id: String,
    pub timestamp_secs: i64,
    pub duplicate: bool,
}

/// Standard Webhooks verifier with bounded in-memory deduplication.
pub struct Verifier {
    key: ring::hmac::Key,
    seen: Mutex<SeenIds>,
}

#[derive(Default)]
struct SeenIds {
    order: VecDeque<String>,
    set: HashSet<String>,
}

impl SeenIds {
    fn insert_is_new(&mut self, id: String) -> bool {
        if !self.set.insert(id.clone()) {
            return false;
        }
        while self.order.len() >= MAX_SEEN_IDS {
            if let Some(oldest) = self.order.pop_front() {
                self.set.remove(&oldest);
            }
        }
        self.order.push_back(id);
        true
    }
}

impl Verifier {
    /// Construct a verifier from a Linq signing secret (`whsec_<base64>` or raw base64).
    ///
    /// # Errors
    /// Returns [`VerifyError::InvalidSecret`] when the secret is empty or not valid base64.
    pub fn new(signing_secret: &str) -> Result<Self, VerifyError> {
        let trimmed = signing_secret.trim();
        let encoded = trimmed.strip_prefix("whsec_").unwrap_or(trimmed);
        let key_bytes = STANDARD
            .decode(encoded)
            .map_err(|_| VerifyError::InvalidSecret)?;
        if key_bytes.is_empty() {
            return Err(VerifyError::InvalidSecret);
        }
        Ok(Self {
            key: ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &key_bytes),
            seen: Mutex::default(),
        })
    }

    /// Verify `"{webhook-id}.{webhook-timestamp}.{raw_body}"` with ±5 minute drift check.
    ///
    /// # Errors
    /// Returns a [`VerifyError`] when headers are missing, stale, or fail HMAC verification.
    pub fn verify(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        now_secs: i64,
    ) -> Result<VerifiedDelivery, VerifyError> {
        let id = header_str(headers, "webhook-id").ok_or(VerifyError::MissingHeaders)?;
        let ts_raw = header_str(headers, "webhook-timestamp").ok_or(VerifyError::MissingHeaders)?;
        let sig_hdr =
            header_str(headers, "webhook-signature").ok_or(VerifyError::MissingHeaders)?;

        let timestamp_secs: i64 = ts_raw.parse().map_err(|_| VerifyError::InvalidTimestamp)?;
        if now_secs.abs_diff(timestamp_secs) > MAX_TIMESTAMP_DRIFT_SECS.cast_unsigned() {
            return Err(VerifyError::StaleTimestamp);
        }

        let cap = id
            .len()
            .saturating_add(ts_raw.len())
            .saturating_add(body.len())
            .saturating_add(2);
        let mut signed = Vec::with_capacity(cap);
        signed.extend_from_slice(id.as_bytes());
        signed.push(b'.');
        signed.extend_from_slice(ts_raw.as_bytes());
        signed.push(b'.');
        signed.extend_from_slice(body);

        let valid = sig_hdr.split_whitespace().any(|cand| {
            cand.strip_prefix("v1,")
                .and_then(|enc| {
                    tilo_failure::ignored!(
                        "malformed base64 signature candidate simply does not match",
                        STANDARD.decode(enc).ok()
                    )
                })
                .is_some_and(|tag| ring::hmac::verify(&self.key, &signed, &tag).is_ok())
        });
        if !valid {
            return Err(VerifyError::BadSignature);
        }

        let is_new = self.seen.lock_recover().insert_is_new(id.to_owned());
        Ok(VerifiedDelivery {
            webhook_id: id.to_owned(),
            timestamp_secs,
            duplicate: !is_new,
        })
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|v| {
            tilo_failure::ignored!(
                "non-ASCII webhook header is treated as missing",
                v.to_str().ok()
            )
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Detect Linq / carrier mandatory opt-out keywords on an inbound text message.
#[must_use]
pub fn is_opt_out_keyword(text: &str) -> bool {
    let trimmed = text.trim();
    if matches!(
        trimmed,
        "STOP" | "UNSUBSCRIBE" | "OPTOUT" | "CANCEL" | "END" | "QUIT"
    ) {
        return true;
    }
    let collapsed: String = trimmed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    collapsed == "optout"
}

#[derive(Clone, Debug, Deserialize)]
pub struct WebhookEnvelope {
    #[serde(default)]
    pub event_id: String,
    #[serde(default)]
    pub event_type: String,
    #[serde(default)]
    pub data: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboundEvent {
    MessageReceived(InboundMessage),
    ReactionAdded(InboundReaction),
    PollVoteAdded(InboundPollVote),
    MessageFailed(InboundMessageFailure),
    PhoneStatusUpdated(InboundPhoneStatus),
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundMessage {
    pub chat_id: String,
    pub message_id: String,
    pub sender_handle: String,
    pub is_from_me: bool,
    pub service: String,
    pub text: String,
    pub reply_to_message_id: Option<String>,
    pub media_urls: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundReaction {
    pub chat_id: String,
    pub message_id: String,
    pub sender_handle: String,
    pub is_from_me: bool,
    pub reaction_type: String,
    pub custom_emoji: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundPollVote {
    pub chat_id: String,
    pub message_id: String,
    pub voter_handle: String,
    pub is_from_me: bool,
    pub option_id: String,
    pub option_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundMessageFailure {
    pub chat_id: String,
    pub message_id: String,
    pub error_code: Option<i64>,
    pub error_message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundPhoneStatus {
    pub phone_number: String,
    pub new_state: String,
}

/// Decode a raw JSON webhook body into a typed [`InboundEvent`].
///
/// # Errors
/// Returns an error when the JSON envelope or required event fields are missing.
pub fn parse_event(body: &[u8]) -> Result<(String, InboundEvent), String> {
    let env: WebhookEnvelope =
        serde_json::from_slice(body).map_err(|e| format!("invalid webhook JSON: {e}"))?;
    let d = &env.data;
    let event = match env.event_type.as_str() {
        "message.received" => decode_message_received(d)?,
        "reaction.added" => {
            let (_, sender_handle, is_from_me) =
                actor(d, &["from_handle", "sender_handle"], &["from"], false);
            InboundEvent::ReactionAdded(InboundReaction {
                chat_id: req_str(d, &["chat_id"], None, "reaction.added missing chat_id")?,
                message_id: req_str(
                    d,
                    &["message_id"],
                    None,
                    "reaction.added missing message_id",
                )?,
                sender_handle,
                is_from_me,
                reaction_type: str_or(d, &["type", "reaction_type"]),
                custom_emoji: str_field(d, &["custom_emoji"]).map(ToOwned::to_owned),
            })
        }
        "poll.vote.added" => {
            let (_, voter_handle, is_from_me) = actor(
                d,
                &["voter", "from_handle"],
                &["voter_handle", "from"],
                true,
            );
            let opt = d.get("option");
            InboundEvent::PollVoteAdded(InboundPollVote {
                chat_id: req_str(
                    d,
                    &["chat_id"],
                    Some(("chat", &["id"])),
                    "poll.vote.added missing chat_id",
                )?,
                message_id: req_str(
                    d,
                    &["message_id", "poll_message_id"],
                    Some(("poll", &["message_id", "id"])),
                    "poll.vote.added missing message_id",
                )?,
                voter_handle,
                is_from_me,
                option_id: str_field(d, &["option_id"])
                    .or_else(|| opt.and_then(|o| str_field(o, &["id"])))
                    .unwrap_or_default()
                    .to_owned(),
                option_text: str_field(d, &["option_text"])
                    .or_else(|| opt.and_then(|o| str_field(o, &["text"])))
                    .unwrap_or_default()
                    .to_owned(),
            })
        }
        "message.failed" => InboundEvent::MessageFailed(InboundMessageFailure {
            chat_id: str_or(d, &["chat_id"]),
            message_id: str_or(d, &["id", "message_id"]),
            error_code: d
                .get("error_code")
                .or_else(|| d.get("code"))
                .or_else(|| d.get("error").and_then(|e| e.get("code")))
                .and_then(Value::as_i64),
            error_message: str_field(d, &["error_message", "reason"])
                .or_else(|| d.get("error").and_then(|e| str_field(e, &["message"])))
                .unwrap_or_default()
                .to_owned(),
        }),
        "phone_number.status_updated" => InboundEvent::PhoneStatusUpdated(InboundPhoneStatus {
            phone_number: str_or(d, &["phone_number"]),
            new_state: str_or(d, &["new_state", "new_reputation", "status"]),
        }),
        other => InboundEvent::Other(other.to_owned()),
    };
    Ok((env.event_id, event))
}

fn str_field<'a>(obj: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| {
        obj.get(*k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    })
}

fn str_or(obj: &Value, keys: &[&str]) -> String {
    str_field(obj, keys).unwrap_or_default().to_owned()
}

fn req_str(
    data: &Value,
    keys: &[&str],
    nested: Option<(&str, &[&str])>,
    err: &str,
) -> Result<String, String> {
    str_field(data, keys)
        .or_else(|| nested.and_then(|(k, nk)| data.get(k).and_then(|o| str_field(o, nk))))
        .map(ToOwned::to_owned)
        .ok_or_else(|| err.to_owned())
}

fn actor<'a>(
    data: &'a Value,
    obj_keys: &[&str],
    fallback_keys: &[&str],
    obj_me_first: bool,
) -> (Option<&'a Value>, String, bool) {
    let obj = obj_keys.iter().find_map(|k| data.get(*k));
    let handle = obj
        .and_then(|o| str_field(o, &["handle"]))
        .or_else(|| str_field(data, fallback_keys))
        .unwrap_or_default()
        .to_owned();
    let top_me = data.get("is_from_me").and_then(Value::as_bool);
    let obj_me = obj.and_then(|o| o.get("is_me")).and_then(Value::as_bool);
    let is_from_me = if obj_me_first {
        obj_me.or(top_me)
    } else {
        top_me.or(obj_me)
    }
    .unwrap_or(false);
    (obj, handle, is_from_me)
}

fn decode_message_received(data: &Value) -> Result<InboundEvent, String> {
    let chat_id = req_str(
        data,
        &["chat_id"],
        Some(("chat", &["id"])),
        "message.received missing chat_id",
    )?;
    let (sender_obj, sender_handle, is_from_me) =
        actor(data, &["sender_handle"], &["from", "sender"], false);
    let service = str_field(data, &["service"])
        .or_else(|| sender_obj.and_then(|s| str_field(s, &["service"])))
        .unwrap_or("iMessage")
        .to_owned();
    let (mut text_parts, mut media_urls) = (Vec::new(), Vec::new());
    if let Some(parts) = data.get("parts").and_then(Value::as_array) {
        for part in parts {
            match str_field(part, &["type"]) {
                Some("text") => {
                    if let Some(v) = str_field(part, &["value"]) {
                        text_parts.push(v.to_owned());
                    }
                }
                Some("media") => {
                    if let Some(u) = str_field(part, &["url"]) {
                        media_urls.push(u.to_owned());
                    }
                }
                _ => {}
            }
        }
    }
    if text_parts.is_empty()
        && let Some(plain) = str_field(data, &["text", "body"])
    {
        text_parts.push(plain.to_owned());
    }
    Ok(InboundEvent::MessageReceived(InboundMessage {
        chat_id,
        message_id: str_or(data, &["id", "message_id"]),
        sender_handle,
        is_from_me,
        service,
        text: text_parts.join("\n"),
        reply_to_message_id: data
            .get("reply_to")
            .and_then(|r| str_field(r, &["message_id"]))
            .map(ToOwned::to_owned),
        media_urls,
    }))
}
