//! Downloading one page: text reduced to readable text, anything else
//! handed back whole for the caller to keep.

use std::fmt;
use std::time::Duration;

use serde::Serialize;
use url::Url;

use crate::guard::{Refusal, check_address, check_url};
use crate::readable;
use crate::search::read_bytes_capped;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchLimits {
    /// The most bytes downloaded; a longer page is cut there and marked
    /// truncated.
    pub max_bytes: usize,
    pub timeout: Duration,
    pub max_redirects: u8,
}

impl Default for FetchLimits {
    fn default() -> Self {
        Self {
            max_bytes: 5 * 1024 * 1024,
            timeout: Duration::from_secs(15),
            max_redirects: 5,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FetchedPage {
    pub url: String,
    pub status: u16,
    pub content_type: String,
    /// Whether the download stopped at [`FetchLimits::max_bytes`]. Only a
    /// text body is ever cut: a binary one that does not fit is refused
    /// ([`FetchError::TooLarge`]).
    pub truncated: bool,
    #[serde(flatten)]
    pub body: FetchedBody,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum FetchedBody {
    Text {
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        text: String,
        /// Why `text` is not what the page shows a person, where a read
        /// without a browser cannot see that. Told to the reader by whoever
        /// answers the read, never sent on with the text.
        #[serde(skip)]
        needs_browser: Option<readable::NeedsBrowser>,
    },
    /// Anything else (a PDF, an image, an archive), whole, as the server
    /// sent it. Never interpreted here: the caller stores it as content.
    Binary {
        #[serde(skip)]
        bytes: Vec<u8>,
        /// How many bytes it is.
        len: usize,
    },
}

impl FetchedPage {
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match &self.body {
            FetchedBody::Text { text, .. } => Some(text),
            FetchedBody::Binary { .. } => None,
        }
    }

    #[must_use]
    pub fn title(&self) -> Option<&str> {
        match &self.body {
            FetchedBody::Text { title, .. } => title.as_deref(),
            FetchedBody::Binary { .. } => None,
        }
    }

    /// Why the page's text is not what it shows a person, where a read
    /// without a browser cannot see that.
    #[must_use]
    pub fn needs_browser(&self) -> Option<readable::NeedsBrowser> {
        match &self.body {
            FetchedBody::Text { needs_browser, .. } => *needs_browser,
            FetchedBody::Binary { .. } => None,
        }
    }
}

/// Why a page could not be fetched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    InvalidUrl(String),
    Refused(Refusal),
    Status(u16),
    /// The body is not text and larger than [`FetchLimits::max_bytes`], so
    /// it cannot be kept whole.
    TooLarge(usize),
    Redirects,
    /// The fetch took longer than [`FetchLimits::timeout`].
    Timeout,
    Network(String),
}

impl FetchError {
    #[must_use]
    pub const fn retryable(&self) -> bool {
        match self {
            Self::Timeout | Self::Network(_) => true,
            Self::Status(status) => *status == 429 || *status >= 500,
            Self::InvalidUrl(_) | Self::Refused(_) | Self::TooLarge(_) | Self::Redirects => false,
        }
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(reason) => write!(f, "not a web address: {reason}"),
            Self::Refused(refusal) => refusal.fmt(f),
            Self::Status(429) => f.write_str(
                "the server is limiting how often it answers (HTTP 429): try again later",
            ),
            Self::Status(status @ (401 | 403)) => write!(
                f,
                "the server refused to show this without signing in (HTTP {status})"
            ),
            Self::Status(404) => f.write_str("there is no page at this address (HTTP 404)"),
            Self::Status(status) => write!(f, "the server answered HTTP {status}"),
            Self::TooLarge(limit) => write!(
                f,
                "the file is larger than {}, the most one fetch keeps",
                tilo_formats::sized_source(
                    u64::try_from(*limit).unwrap_or(u64::MAX),
                    tilo_formats::Units::Mebibytes
                )
            ),
            Self::Redirects => f.write_str("too many redirects, or one to an unusable address"),
            Self::Timeout => f.write_str("the page took too long"),
            Self::Network(reason) => write!(f, "could not download the page: {reason}"),
        }
    }
}

impl std::error::Error for FetchError {}

/// Download `url`: text reduced to readable text, anything else whole.
///
/// Every hop, the first and each redirect, is checked by [`check_url`], and
/// where the name resolves here by [`check_address`], before a request goes
/// out, so a redirect cannot lead somewhere the first address could not.
/// What keeps a request off a local address for good is `client`'s own
/// lookup: [`crate::client`] dials a name only where that lookup found it
/// public, so `client` is the one it makes.
pub async fn fetch(
    client: &tilo_net::Client,
    url: &str,
    limits: &FetchLimits,
) -> Result<FetchedPage, FetchError> {
    fetch_reaching(client, url, limits, &Reach::Web(early())).await
}

/// [`fetch`] from a fixture server on this machine, which [`fetch`] refuses
/// to reach: for tests of what a fetch makes of a body, never for a service.
///
/// # Errors
///
/// As [`fetch`], without its refusal of local addresses.
#[cfg(feature = "fixture-servers")]
pub async fn fetch_fixture(
    client: &tilo_net::Client,
    url: &str,
    limits: &FetchLimits,
) -> Result<FetchedPage, FetchError> {
    fetch_reaching(client, url, limits, &Reach::Fixture).await
}

/// [`fetch`], looking a name up by `lookup` where [`fetch`] asks the
/// system's resolver before it has the client dial: every refusal of
/// [`fetch`] holds. For a test whose names no resolver knows; `client`
/// resolves as the test made it.
///
/// # Errors
///
/// As [`fetch`].
#[cfg(all(feature = "fixture-servers", not(target_family = "wasm")))]
pub async fn fetch_looking_up(
    client: &tilo_net::Client,
    url: &str,
    limits: &FetchLimits,
    lookup: tilo_net::Lookup,
) -> Result<FetchedPage, FetchError> {
    fetch_reaching(client, url, limits, &Reach::Web(lookup)).await
}

/// What looks a name up before the client is asked to dial it: a resolver
/// here, and nothing in a page, which has none.
#[cfg(not(target_family = "wasm"))]
type Early = tilo_net::Lookup;
#[cfg(target_family = "wasm")]
type Early = ();

/// The system's resolver, where there is one.
#[cfg(not(target_family = "wasm"))]
fn early() -> Early {
    crate::guard::system_lookup()
}
#[cfg(target_family = "wasm")]
const fn early() -> Early {}

enum Reach {
    /// Public web addresses only: an address is judged as written, and a
    /// name by what the lookup held here resolves it to, before the client
    /// dials it by its own.
    Web(Early),
    #[cfg_attr(
        not(feature = "fixture-servers"),
        allow(dead_code, reason = "only fixture-server builds construct it")
    )]
    Fixture,
}

async fn fetch_reaching(
    client: &tilo_net::Client,
    url: &str,
    limits: &FetchLimits,
    reach: &Reach,
) -> Result<FetchedPage, FetchError> {
    let url = Url::parse(url.trim()).map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
    tokio::time::timeout(limits.timeout, fetch_from(client, url, limits, reach))
        .await
        .unwrap_or(Err(FetchError::Timeout))
}

async fn fetch_from(
    client: &tilo_net::Client,
    mut url: Url,
    limits: &FetchLimits,
    reach: &Reach,
) -> Result<FetchedPage, FetchError> {
    url.set_fragment(None);
    let mut hops = 0u8;
    let mut response = loop {
        if let Reach::Web(early) = reach {
            check_url(&url).map_err(FetchError::Refused)?;
            check_resolved(&url, early).await?;
        }
        let response = client
            .get(url.as_str())
            .header(
                "accept",
                "text/html,application/xhtml+xml,text/plain;q=0.9,application/json;q=0.8,*/*;q=0.1",
            )
            .send()
            .await
            .map_err(|error| match error {
                // The client's own lookup found the name on this device or
                // its network: nothing was sent.
                tilo_net::NetError::Blocked(_) => {
                    FetchError::Refused(Refusal::Local(url.domain().unwrap_or_default().to_owned()))
                }
                error => FetchError::Network(error.to_string()),
            })?;
        if !response.status().is_redirection() {
            break response;
        }
        hops = hops.saturating_add(1);
        if hops > limits.max_redirects {
            return Err(FetchError::Redirects);
        }
        url = response
            .headers()
            .get(tilo_net::header::LOCATION)
            .and_then(|location| location.to_str().ok())
            .and_then(|location| url.join(location).ok())
            .ok_or(FetchError::Redirects)?;
        url.set_fragment(None);
    };
    let status = response.status().as_u16();
    if !response.status().is_success() {
        return Err(FetchError::Status(status));
    }
    let content_type = response
        .headers()
        .get(tilo_net::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let (bytes, truncated) = read_bytes_capped(&mut response, limits.max_bytes)
        .await
        .map_err(|e| FetchError::Network(e.to_string()))?;
    let kind = match Kind::of(&content_type) {
        Kind::Unlabelled => Kind::sniff(&bytes),
        kind => kind,
    };
    let body = match kind {
        Kind::Binary => {
            if truncated {
                return Err(FetchError::TooLarge(limits.max_bytes));
            }
            FetchedBody::Binary {
                len: bytes.len(),
                bytes,
            }
        }
        Kind::Html | Kind::Unlabelled => {
            let page = readable::extract(&String::from_utf8_lossy(&bytes), &url);
            FetchedBody::Text {
                title: page.title,
                text: page.text,
                needs_browser: page.needs_browser,
            }
        }
        Kind::Json => FetchedBody::Text {
            title: None,
            text: pretty_json(&bytes, truncated),
            needs_browser: None,
        },
        Kind::Text => FetchedBody::Text {
            title: None,
            text: String::from_utf8_lossy(&bytes).trim().to_owned(),
            needs_browser: None,
        },
    };
    Ok(FetchedPage {
        url: url.into(),
        status,
        content_type: media_type(&content_type).to_owned(),
        truncated,
        body,
    })
}

/// JSON as indented text, so a reader sees its structure; a body cut short
/// or not valid JSON stays as sent.
fn pretty_json(bytes: &[u8], truncated: bool) -> String {
    let sent = || String::from_utf8_lossy(bytes).trim().to_owned();
    if truncated {
        return sent();
    }
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_else(sent)
}

/// Refuse a name that resolves to this device or its network, early and in
/// plain words. This look decides nothing for good: the connection resolves
/// the name itself, and what holds is the lookup of [`crate::client`], which
/// dials only the addresses it checked.
///
/// A lookup that fails is not a refusal: inside a sandbox without a resolver
/// the egress proxy resolves instead, and it refuses local destinations
/// itself. A name that resolves to both public and local addresses is
/// refused, since the connection might take either.
async fn check_resolved(url: &Url, early: &Early) -> Result<(), FetchError> {
    let Some(url::Host::Domain(name)) = url.host() else {
        return Ok(());
    };
    #[cfg(not(target_family = "wasm"))]
    {
        let Ok(addresses) = early(name.to_owned()).await else {
            return Ok(());
        };
        for address in addresses {
            check_address(address)
                .map_err(|_| FetchError::Refused(Refusal::Local(name.to_owned())))?;
        }
    }
    #[cfg(target_family = "wasm")]
    let _ = (name, early);
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Html,
    Json,
    Text,
    Binary,
    Unlabelled,
}

impl Kind {
    fn of(content_type: &str) -> Self {
        let media = media_type(content_type).to_ascii_lowercase();
        match media.as_str() {
            "" | "application/octet-stream" => Self::Unlabelled,
            "text/html" | "application/xhtml+xml" => Self::Html,
            "application/json" => Self::Json,
            _ if media.ends_with("+json") => Self::Json,
            "application/xml"
            | "application/rss+xml"
            | "application/atom+xml"
            | "application/javascript" => Self::Text,
            _ if media.ends_with("+xml") => Self::Text,
            _ if media.starts_with("text/") => Self::Text,
            _ => Self::Binary,
        }
    }

    /// What an unlabelled body is, from its first bytes: text is valid
    /// UTF-8 without NUL bytes, HTML text that says so.
    fn sniff(bytes: &[u8]) -> Self {
        let head = bytes.get(..bytes.len().min(1024)).unwrap_or_default();
        let text = match std::str::from_utf8(head) {
            Ok(text) => text,
            // A multi-byte character cut by the 1 KiB window is still text.
            Err(error) if error.error_len().is_none() => head
                .get(..error.valid_up_to())
                .and_then(|valid| std::str::from_utf8(valid).ok())
                .unwrap_or_default(),
            Err(_) => return Self::Binary,
        };
        if text.contains('\0') {
            return Self::Binary;
        }
        let start: String = text
            .trim_start()
            .chars()
            .take(256)
            .collect::<String>()
            .to_ascii_lowercase();
        if start.starts_with("<!doctype html") || start.contains("<html") {
            Self::Html
        } else if start.starts_with('{') || start.starts_with('[') {
            Self::Json
        } else {
            Self::Text
        }
    }
}

fn media_type(content_type: &str) -> &str {
    content_type.split(';').next().unwrap_or("").trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_kinds_are_read_and_binary_ones_kept_whole() {
        assert_eq!(Kind::of("text/html; charset=utf-8"), Kind::Html);
        assert_eq!(Kind::of("application/xhtml+xml"), Kind::Html);
        assert_eq!(Kind::of("text/plain"), Kind::Text);
        assert_eq!(Kind::of("application/json; charset=utf-8"), Kind::Json);
        assert_eq!(Kind::of("application/ld+json"), Kind::Json);
        assert_eq!(Kind::of(""), Kind::Unlabelled);
        assert_eq!(Kind::of("application/pdf"), Kind::Binary);
        assert_eq!(Kind::of("image/png"), Kind::Binary);
        assert_eq!(Kind::sniff(b"  <!DOCTYPE html><p>x"), Kind::Html);
        assert_eq!(Kind::sniff(b"just words"), Kind::Text);
        assert_eq!(Kind::sniff(b"{\"a\": 1}"), Kind::Json);
        assert_eq!(Kind::sniff(b"%PDF-1.7\n\x00\xff\xfe"), Kind::Binary);
        assert_eq!(Kind::sniff(b"\x89PNG\r\n\x1a\n"), Kind::Binary);
    }

    #[test]
    fn json_is_indented_unless_cut_or_malformed() {
        assert_eq!(
            pretty_json(br#"{"name":"tilo","stars":[1,2]}"#, false),
            "{\n  \"name\": \"tilo\",\n  \"stars\": [\n    1,\n    2\n  ]\n}"
        );
        assert_eq!(pretty_json(br#"{"name":"ti"#, true), r#"{"name":"ti"#);
        assert_eq!(pretty_json(b"not json", false), "not json");
    }

    #[test]
    fn a_fetch_limit_reads_in_the_binary_unit_it_is_set_in() {
        assert_eq!(
            FetchError::TooLarge(5 * 1024 * 1024).to_string(),
            "the file is larger than 5 MiB, the most one fetch keeps"
        );
    }

    #[test]
    fn only_server_trouble_is_worth_retrying() {
        assert!(FetchError::Timeout.retryable());
        assert!(FetchError::Status(503).retryable());
        assert!(FetchError::Status(429).retryable());
        assert!(!FetchError::Status(404).retryable());
        assert!(!FetchError::Refused(Refusal::Credentials).retryable());
    }

    #[test]
    fn local_addresses_are_refused_before_any_request() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = crate::client().unwrap();
        for url in [
            "http://127.0.0.1:9/",
            "http://localhost/",
            "file:///etc/passwd",
            "not a url",
        ] {
            let error = runtime
                .block_on(fetch(&client, url, &FetchLimits::default()))
                .unwrap_err();
            assert!(
                matches!(error, FetchError::Refused(_) | FetchError::InvalidUrl(_)),
                "{url}: {error:?}"
            );
        }
    }
}
