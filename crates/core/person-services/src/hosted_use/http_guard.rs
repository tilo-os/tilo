//! Shared HTTP boundary guards and L7 credential-injection proxy core.

use std::time::Duration;

use accounts::vault_items::{self, ItemId, ItemKind, KeyIn, Place, UsedFor};
use tilo_actions::text::base64_encode;
use tilo_net::{HeaderMap, HeaderName, HeaderValue, Method, Url};

use crate::VaultAt;

use crate::connections::wire::{
    Destinations, Lookup, check_destination, guarded_client, is_non_public_literal, refused_address,
};

pub(super) const MAX_URL_BYTES: usize = 2_048;
const MAX_HEADERS: usize = 32;
const MAX_HEADER_BYTES: usize = 4 * 1024;
const MAX_ANSWER_HEADERS: usize = 64;
const MAX_ANSWER_HEADER_BYTES: usize = 2 * 1024;
pub(super) const WITHHELD: &str = "[withheld]";
pub(super) const UNREACHED: &str = "The service could not be reached";
pub(super) const NO_ANSWER_IN_TIME: &str = "The service did not answer in time";
pub(super) const INSIDE: &str =
    "That address is inside this server's own network, where no key is sent";
const CANNOT_RIDE: &str = "That key cannot be sent the way its item says";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UrlGuardError {
    InvalidUrl,
    EmbeddedCredentials,
    NotHttps,
    DisallowedDestination,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AcceptEncodingPolicy {
    #[allow(
        dead_code,
        reason = "reserved for callers that preserve caller Accept-Encoding"
    )]
    Preserve,
    ForceIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum HeaderGuardError {
    TooManyHeaders,
    ReservedHeader(String),
    ValueTooLarge,
    InvalidName,
    InvalidValue,
}

pub(super) struct GuardedRequest {
    pub(super) method: Method,
    pub(super) url: Url,
    pub(super) headers: Vec<(HeaderName, HeaderValue)>,
    pub(super) body: Vec<u8>,
    pub(super) deadline: Duration,
    pub(super) max_body_bytes: usize,
}

pub(super) struct ScrubbedResponse {
    pub(super) status: u16,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Vec<u8>,
    pub(super) truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GuardedSendError {
    RefusedAddress,
    TimedOut,
    Unreached,
    CutShort,
}

impl GuardedSendError {
    pub(super) fn into_status_message(self, cut_short: &'static str) -> (u16, String) {
        match self {
            Self::RefusedAddress => (403, INSIDE.to_owned()),
            Self::TimedOut => (504, NO_ANSWER_IN_TIME.to_owned()),
            Self::Unreached => (502, UNREACHED.to_owned()),
            Self::CutShort => (502, cut_short.to_owned()),
        }
    }
}

pub(super) fn absorb_bytes(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
    hasher.update(bytes);
}

pub(super) struct VaultPreflight<'a> {
    pub(super) vault: VaultAt<'a>,
    pub(super) item: ItemId,
    pub(super) item_id: String,
    pub(super) kind: ItemKind,
    pub(super) key_in: KeyIn,
}

impl<'a> VaultPreflight<'a> {
    pub(super) async fn open(
        vault: VaultAt<'a>,
        raw_item: &str,
        url: &Url,
        place: &Place,
    ) -> Result<Self, (u16, String)> {
        let item_id = normalize_entry_id(raw_item).to_owned();
        let item = ItemId::parse(&item_id)
            .ok_or_else(|| (404, vault_items::ItemError::NotFound.to_string()))?;
        let checked = vault
            .changing(|items| {
                let res = match items.fits(&item, ItemKind::Key, std::slice::from_ref(place)) {
                    Ok(_) => match items.key_in(&item) {
                        Ok(key_in) => Ok((ItemKind::Key, key_in)),
                        Err(e) => Err((403, e.to_string())),
                    },
                    Err(vault_items::ItemError::WrongKind) => items
                        .fits(&item, ItemKind::Login, std::slice::from_ref(place))
                        .map(|_| (ItemKind::Login, KeyIn::Basic))
                        .map_err(|e| (403, e.to_string())),
                    Err(e) => Err((
                        if matches!(e, vault_items::ItemError::NotFound) {
                            404
                        } else {
                            403
                        },
                        e.to_string(),
                    )),
                };
                Ok(res)
            })
            .await
            .map_err(|e| (500, e))?;
        let (kind, key_in) = checked?;
        rides_alone(url, &key_in).map_err(|r| (400, r))?;
        Ok(Self {
            vault,
            item,
            item_id,
            kind,
            key_in,
        })
    }

    pub(super) async fn release_and_key(
        self,
        place: &Place,
        by: &str,
        purpose: UsedFor<'_>,
        method: &Method,
        url: &mut Url,
        headers: &mut Vec<(HeaderName, HeaderValue)>,
    ) -> Result<Struck, (u16, String)> {
        let what = format!("{} {}", method.as_str(), url.path());
        let released = self
            .vault
            .changing(|items| {
                items.use_for(
                    &self.item,
                    self.kind,
                    std::slice::from_ref(place),
                    by,
                    UsedFor {
                        what: &what,
                        ..purpose
                    },
                )
            })
            .await
            .map_err(|e| (403, e))?;
        keyed(url, headers, &self.key_in, &released).map_err(|r| (400, r))
    }
}

pub(super) fn normalize_entry_id(raw: &str) -> &str {
    let t = raw.trim();
    t.strip_prefix("vault.item:").unwrap_or(t)
}

fn senders_own(name: &str) -> bool {
    name.starts_with("x-forwarded-")
        || matches!(
            name,
            "authorization"
                | "connection"
                | "content-length"
                | "cookie"
                | "expect"
                | "forwarded"
                | "host"
                | "keep-alive"
                | "proxy-authorization"
                | "proxy-connection"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
                | "x-http-method"
                | "x-http-method-override"
                | "x-method-override"
                | "x-original-url"
                | "x-real-ip"
                | "x-rewrite-url"
        )
}

fn not_handed_back(n: &str) -> bool {
    matches!(
        n,
        "authorization"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "set-cookie"
            | "set-cookie2"
    )
}

fn response_framing_header(n: &str) -> bool {
    matches!(
        n,
        "connection"
            | "content-length"
            | "keep-alive"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

pub(super) fn validate_url(raw: &str, reach: Destinations) -> Result<(Url, Place), UrlGuardError> {
    let text = raw.trim();
    if text.is_empty() || text.len() > MAX_URL_BYTES {
        return Err(UrlGuardError::InvalidUrl);
    }
    let mut url = Url::parse(text).map_err(|_| UrlGuardError::InvalidUrl)?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(UrlGuardError::EmbeddedCredentials);
    }
    let plain_inside =
        url.scheme() == "http" && reach == Destinations::Any && is_non_public_literal(&url);
    if url.scheme() != "https" && !plain_inside {
        return Err(UrlGuardError::NotHttps);
    }
    check_destination(&url, reach).map_err(|_| UrlGuardError::DisallowedDestination)?;
    url.set_fragment(None);
    let place =
        Place::parse(&url.origin().ascii_serialization()).map_err(|_| UrlGuardError::InvalidUrl)?;
    Ok((url, place))
}

pub(super) fn sanitize_request_headers<'a>(
    raw: impl IntoIterator<Item = (&'a str, &'a str)>,
    key_in: Option<&KeyIn>,
    encoding: AcceptEncodingPolicy,
) -> Result<Vec<(HeaderName, HeaderValue)>, HeaderGuardError> {
    let (reserved, mut out, mut seen) = (key_in.and_then(KeyIn::header), Vec::new(), 0_usize);
    for (name, value) in raw {
        seen = seen.saturating_add(1);
        if seen > MAX_HEADERS {
            return Err(HeaderGuardError::TooManyHeaders);
        }
        let lower = name.trim().to_ascii_lowercase();
        if encoding == AcceptEncodingPolicy::ForceIdentity && lower == "accept-encoding" {
            continue;
        }
        if senders_own(&lower) || reserved.as_deref() == Some(lower.as_str()) {
            return Err(HeaderGuardError::ReservedHeader(lower));
        }
        if value.len() > MAX_HEADER_BYTES {
            return Err(HeaderGuardError::ValueTooLarge);
        }
        out.push((
            HeaderName::from_bytes(lower.as_bytes()).map_err(|_| HeaderGuardError::InvalidName)?,
            HeaderValue::from_str(value).map_err(|_| HeaderGuardError::InvalidValue)?,
        ));
    }
    if encoding == AcceptEncodingPolicy::ForceIdentity {
        out.push((
            HeaderName::from_static("accept-encoding"),
            HeaderValue::from_static("identity"),
        ));
    }
    Ok(out)
}

pub(super) fn rides_alone(url: &Url, key_in: &KeyIn) -> Result<(), String> {
    match key_in {
        KeyIn::Query { name } if url.query_pairs().any(|(n, _)| n == *name) => Err(format!(
            "The parameter {name} is not yours to set: the key rides in it"
        )),
        _ => Ok(()),
    }
}

pub(super) fn key_header(name: &str, text: &str) -> Result<(HeaderName, HeaderValue), String> {
    let name = HeaderName::from_bytes(name.to_ascii_lowercase().as_bytes())
        .map_err(|_| CANNOT_RIDE.to_owned())?;
    let mut value = HeaderValue::from_str(text).map_err(|_| CANNOT_RIDE.to_owned())?;
    value.set_sensitive(true);
    Ok((name, value))
}

fn keyed(
    url: &mut Url,
    sent: &mut Vec<(HeaderName, HeaderValue)>,
    key_in: &KeyIn,
    key: &vault_items::Released,
) -> Result<Struck, String> {
    let s = key.secret.as_str();
    match key_in {
        KeyIn::Bearer => sent.push(key_header("authorization", &format!("Bearer {s}"))?),
        KeyIn::Basic => {
            let pair = if key.username.is_empty() {
                format!("{s}:")
            } else {
                format!("{}:{s}", key.username)
            };
            sent.push(key_header(
                "authorization",
                &format!("Basic {}", base64_encode(pair.as_bytes(), false, true)),
            )?);
            return Ok(Struck::of(&[s, pair.as_str()]));
        }
        KeyIn::Header { name, scheme } if scheme.is_empty() => sent.push(key_header(name, s)?),
        KeyIn::Header { name, scheme } => {
            sent.push(key_header(name, &format!("{scheme} {s}"))?);
        }
        KeyIn::Query { name } => {
            url.query_pairs_mut().append_pair(name, s);
        }
    }
    Ok(Struck::of(&[s]))
}

fn hexadecimal(bytes: &[u8], upper: bool) -> Vec<u8> {
    let t = hex::encode(bytes);
    if upper {
        t.to_ascii_uppercase().into_bytes()
    } else {
        t.into_bytes()
    }
}

pub(super) fn percent(bytes: &[u8], upper: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b);
        } else {
            out.push(b'%');
            out.extend(hexadecimal(&[b], upper));
        }
    }
    out
}

pub(super) struct Struck(Vec<Vec<u8>>);

impl Struck {
    pub(super) fn of(texts: &[&str]) -> Self {
        let mut forms: Vec<Vec<u8>> = Vec::new();
        for text in texts {
            let b = text.as_bytes();
            forms.push(b.to_vec());
            for upper in [true, false] {
                let esc = percent(b, upper);
                forms.push(
                    String::from_utf8_lossy(&esc)
                        .replace("%20", "+")
                        .into_bytes(),
                );
                forms.push(esc);
                forms.push(hexadecimal(b, upper));
            }
            for url_safe in [false, true] {
                for pad in [true, false] {
                    forms.push(base64_encode(b, url_safe, pad).into_bytes());
                }
            }
            if let Ok(q) = serde_json::to_string(text) {
                forms.push(q.trim_matches('"').as_bytes().to_vec());
            }
            forms.push(tilo_actions::text::xml_escape::escape_html_attr(text).into_bytes());
        }
        forms.retain(|f| !f.is_empty());
        forms.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        forms.dedup();
        Self(forms)
    }

    pub(super) fn longest(&self) -> usize {
        self.0.first().map_or(0, Vec::len)
    }

    pub(super) fn out_of_bytes(&self, bytes: &[u8], most: usize) -> Vec<u8> {
        let limit = bytes.len().min(most);
        if self.0.is_empty() {
            return bytes.get(..limit).unwrap_or_default().to_vec();
        }
        let (mut out, mut at) = (Vec::with_capacity(limit), 0);
        while at < limit {
            let rest = bytes.get(at..).unwrap_or_default();
            if let Some(form) = self.0.iter().find(|f| rest.starts_with(f)) {
                out.extend_from_slice(WITHHELD.as_bytes());
                at = at.saturating_add(form.len());
            } else {
                out.extend(rest.first());
                at = at.saturating_add(1);
            }
        }
        out
    }

    pub(super) fn out_of(&self, bytes: &[u8], most: usize) -> String {
        String::from_utf8_lossy(&self.out_of_bytes(bytes, most)).into_owned()
    }
}

fn scrub_response_headers(
    headers: &HeaderMap,
    struck: &Struck,
    strip_framing: bool,
) -> Vec<(String, String)> {
    headers
        .iter()
        .filter(|(n, _)| {
            let l = n.as_str();
            !not_handed_back(l) && (!strip_framing || !response_framing_header(l))
        })
        .take(MAX_ANSWER_HEADERS)
        .map(|(n, v)| {
            (
                n.as_str().to_owned(),
                struck.out_of(v.as_bytes(), MAX_ANSWER_HEADER_BYTES),
            )
        })
        .collect()
}

pub(super) async fn send_and_scrub(
    reach: Destinations,
    lookup: Lookup,
    req: GuardedRequest,
    struck: &Struck,
    strip_framing: bool,
) -> Result<ScrubbedResponse, GuardedSendError> {
    let client = guarded_client(reach, lookup).map_err(|_| GuardedSendError::Unreached)?;
    let mut out = client.request(req.method, req.url).timeout(req.deadline);
    for (n, v) in req.headers {
        out = out.header(n, v);
    }
    if !req.body.is_empty() {
        out = out.body(req.body);
    }
    let mut resp = out.send().await.map_err(|e| {
        if refused_address(&e) {
            GuardedSendError::RefusedAddress
        } else if e.is_timeout() {
            GuardedSendError::TimedOut
        } else {
            GuardedSendError::Unreached
        }
    })?;
    let (status, raw_headers, window, mut body, mut more) = (
        resp.status().as_u16(),
        resp.headers().clone(),
        req.max_body_bytes.saturating_add(struck.longest()),
        Vec::new(),
        false,
    );
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        if e.is_timeout() {
            GuardedSendError::TimedOut
        } else {
            GuardedSendError::CutShort
        }
    })? {
        let left = window.saturating_sub(body.len());
        if chunk.len() > left {
            body.extend(chunk.iter().take(left));
            more = true;
            break;
        }
        body.extend_from_slice(&chunk);
    }
    Ok(ScrubbedResponse {
        status,
        headers: scrub_response_headers(&raw_headers, struck, strip_framing),
        body: struck.out_of_bytes(&body, req.max_body_bytes),
        truncated: more || body.len() > req.max_body_bytes,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test fixture parses static IP literals")]
pub(super) fn answering(
    answers: &[&str],
) -> (Lookup, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::future::Future;
    use std::net::IpAddr;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (ips, asked): (Vec<IpAddr>, _) = (
        answers.iter().map(|ip| ip.parse().unwrap()).collect(),
        Arc::new(AtomicUsize::new(0)),
    );
    let counted = Arc::clone(&asked);
    let lookup: Lookup = Arc::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        let ips = ips.clone();
        Box::pin(async move { Ok::<_, std::io::Error>(ips) })
            as Pin<Box<dyn Future<Output = std::io::Result<Vec<IpAddr>>> + Send>>
    });
    (lookup, asked)
}
