//! Server-hosted, browser-bound OAuth start, callback, and CIMD routes (RFC 9700).

use std::future::Future;
use std::pin::Pin;

use hyper::{HeaderMap, Method, Request, Response, StatusCode, header};

use super::{Body, Web, reply, status};

const START_PREFIX: &str = "/oauth/start/";
const CALLBACK_PATH: &str = "/oauth/callback";
const CLIENT_METADATA_PATH: &str = "/oauth/client.json";
const SECURE_COOKIE_NAME: &str = "__Host-tilo-oauth";
const DEV_COOKIE_NAME: &str = "tilo-oauth";
const STATE_TAG_LEN: usize = 12;
const CSP_VALUE: &str = "default-src 'none'; style-src 'unsafe-inline'";
const MAX_TICKET_LEN: usize = 128;

const MSG_SIGNED_IN: (&str, &str) = (
    "You\u{2019}re signed in",
    "You can close this tab and return to Tilo.",
);
const MSG_CANCELLED: (&str, &str) = (
    "Sign-in was cancelled",
    "Return to Tilo if you want to try again.",
);
const MSG_FAILED: (&str, &str) = (
    "Sign-in could not be completed",
    "Close this tab and start sign-in again from Tilo.",
);

/// Result of completing a browser-bound hosted OAuth callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostedOAuthOutcome {
    SignedIn,
    Cancelled,
}

/// Parameters extracted from an OAuth redirect callback and its bound browser cookie.
#[derive(Clone, Copy, Debug)]
pub struct HostedOAuthCallback<'a> {
    pub state: &'a str,
    pub browser_nonce: Option<&'a str>,
    pub code: Option<&'a str>,
    pub iss: Option<&'a str>,
    pub error: Option<&'a str>,
}

/// Server-side hosted OAuth session store wired by `PersonServices` or an embedder.
pub trait HostedOAuthBackend: Send + Sync {
    /// Public origin for redirect URIs and Client ID Metadata Documents (`None` falls back to
    /// the workspace/listener origin).
    fn public_origin(&self) -> Option<String> {
        None
    }

    /// Atomically consume a single-use start ticket, returning `(authorize_url, browser_nonce)`.
    fn consume_start_ticket(&self, ticket: &str) -> Option<(String, String)>;

    /// Complete an OAuth redirect callback after validating state and browser nonce.
    fn complete_callback<'a>(
        &'a self,
        callback: HostedOAuthCallback<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<HostedOAuthOutcome, String>> + Send + 'a>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route<'a> {
    Start(&'a str),
    Callback,
    ClientMetadata,
}

pub(super) fn parse_route(route: &str) -> Option<Route<'_>> {
    match route {
        CALLBACK_PATH => Some(Route::Callback),
        CLIENT_METADATA_PATH => Some(Route::ClientMetadata),
        _ => route.strip_prefix(START_PREFIX).map(Route::Start),
    }
}

/// Default adapter backed directly by [`tilo_person_services::PersonServices`].
struct PersonServicesOAuth(tilo_person_services::PersonServices);

impl HostedOAuthBackend for PersonServicesOAuth {
    fn consume_start_ticket(&self, ticket: &str) -> Option<(String, String)> {
        self.0.consume_oauth_start_ticket(ticket)
    }

    fn complete_callback<'a>(
        &'a self,
        callback: HostedOAuthCallback<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<HostedOAuthOutcome, String>> + Send + 'a>> {
        Box::pin(async move {
            match self
                .0
                .complete_hosted_oauth(
                    callback.state,
                    callback.browser_nonce,
                    callback.code,
                    callback.iss,
                    callback.error,
                )
                .await?
            {
                tilo_person_services::HostedOAuthOutcome::SignedIn => {
                    Ok(HostedOAuthOutcome::SignedIn)
                }
                tilo_person_services::HostedOAuthOutcome::Cancelled => {
                    Ok(HostedOAuthOutcome::Cancelled)
                }
            }
        })
    }
}

pub(super) async fn handle(
    web: &Web,
    request: &Request<hyper::body::Incoming>,
    route: Route<'_>,
) -> Response<Body> {
    if request.method() != Method::GET {
        let mut resp = status(StatusCode::METHOD_NOT_ALLOWED, "GET only");
        resp.headers_mut()
            .insert(header::ALLOW, header::HeaderValue::from_static("GET"));
        return with_security_headers(resp);
    }
    let Some(workspaces) = web.workspaces.as_ref() else {
        return with_security_headers(status(
            StatusCode::NOT_FOUND,
            "this server hosts no workspaces",
        ));
    };
    let default_backend;
    let backend: &dyn HostedOAuthBackend = if let Some(custom) = web.context.oauth.get() {
        custom.as_ref()
    } else {
        default_backend = PersonServicesOAuth(tilo_person_services::PersonServices::of(workspaces));
        &default_backend
    };
    let origin = backend
        .public_origin()
        .or_else(|| workspaces.public_origin())
        .or_else(|| web.page_origin().map(str::to_owned));
    let plain_loopback = is_plain_loopback_origin(origin.as_deref());
    match route {
        Route::Start(ticket) => handle_start(Some(backend), ticket, plain_loopback),
        Route::Callback => {
            handle_callback(
                Some(backend),
                request.uri().query(),
                request.headers(),
                plain_loopback,
            )
            .await
        }
        Route::ClientMetadata => handle_client_metadata(origin.as_deref()),
    }
}

fn handle_client_metadata(origin: Option<&str>) -> Response<Body> {
    let Some(origin) = origin
        .map(|s| s.trim_end_matches('/'))
        .filter(|s| s.starts_with("https://"))
    else {
        return with_security_headers(status(
            StatusCode::NOT_FOUND,
            "OAuth client metadata requires an https public origin",
        ));
    };
    let doc = serde_json::json!({
        "client_id": format!("{origin}/peer/v1{CLIENT_METADATA_PATH}"),
        "client_name": "Tilo",
        "client_uri": origin,
        "redirect_uris": [format!("{origin}/peer/v1{CALLBACK_PATH}")],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let Ok(bytes) = serde_json::to_vec(&doc) else {
        tracing::error!("failed to encode OAuth client metadata document");
        return with_security_headers(status(
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not encode OAuth client metadata",
        ));
    };
    let mut resp = reply(StatusCode::OK, bytes);
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json; charset=utf-8"),
    );
    h.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("public, max-age=300"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    resp
}

fn handle_start(
    backend: Option<&dyn HostedOAuthBackend>,
    ticket: &str,
    plain_loopback: bool,
) -> Response<Body> {
    if !valid_ticket(ticket) {
        return html_response(StatusCode::BAD_REQUEST, MSG_FAILED, None);
    }
    let Some((authorize_url, browser_nonce)) = backend.and_then(|b| b.consume_start_ticket(ticket))
    else {
        return html_response(StatusCode::BAD_REQUEST, MSG_FAILED, None);
    };
    let Ok(location) = header::HeaderValue::from_str(&authorize_url) else {
        tracing::warn!("OAuth authorize URL is not a valid HTTP Location header");
        return html_response(StatusCode::BAD_REQUEST, MSG_FAILED, None);
    };
    let state = state_from_authorize_url(&authorize_url);
    let cookie_name = cookie_name_for(state.as_deref(), plain_loopback);
    let Ok(cookie) = header::HeaderValue::from_str(&cookie_header(
        &cookie_name,
        &browser_nonce,
        600,
        plain_loopback,
    )) else {
        tracing::warn!("OAuth browser-binding cookie is not a valid Set-Cookie header");
        return html_response(StatusCode::INTERNAL_SERVER_ERROR, MSG_FAILED, None);
    };
    let mut resp = reply(StatusCode::FOUND, Vec::new());
    resp.headers_mut().insert(header::LOCATION, location);
    resp.headers_mut().insert(header::SET_COOKIE, cookie);
    with_security_headers(resp)
}

async fn handle_callback(
    backend: Option<&dyn HostedOAuthBackend>,
    raw_query: Option<&str>,
    headers: &HeaderMap,
    plain_loopback: bool,
) -> Response<Body> {
    let base_name = if plain_loopback {
        DEV_COOKIE_NAME
    } else {
        SECURE_COOKIE_NAME
    };
    let fallback_clear = cookie_header(base_name, "", 0, plain_loopback);
    let query = parse_query(raw_query);
    if query.duplicate {
        return html_response(StatusCode::BAD_REQUEST, MSG_FAILED, Some(&fallback_clear));
    }
    let Some(state) = query.state.as_deref().filter(|v| !v.is_empty()) else {
        return html_response(StatusCode::BAD_REQUEST, MSG_FAILED, Some(&fallback_clear));
    };
    let scoped = cookie_name_for(Some(state), plain_loopback);
    let clear = cookie_header(&scoped, "", 0, plain_loopback);
    let Some(backend) = backend else {
        return html_response(StatusCode::BAD_REQUEST, MSG_FAILED, Some(&clear));
    };
    let nonce = extract_cookie(headers, &scoped).or_else(|| extract_cookie(headers, base_name));
    match backend
        .complete_callback(HostedOAuthCallback {
            state,
            browser_nonce: nonce.as_deref(),
            code: query.code.as_deref(),
            iss: query.iss.as_deref(),
            error: query.error.as_deref(),
        })
        .await
    {
        Ok(HostedOAuthOutcome::SignedIn) => {
            html_response(StatusCode::OK, MSG_SIGNED_IN, Some(&clear))
        }
        Ok(HostedOAuthOutcome::Cancelled) => {
            html_response(StatusCode::OK, MSG_CANCELLED, Some(&clear))
        }
        Err(error) => {
            tracing::warn!(%error, "hosted OAuth callback rejected");
            html_response(StatusCode::BAD_REQUEST, MSG_FAILED, Some(&clear))
        }
    }
}

fn is_plain_loopback_origin(origin: Option<&str>) -> bool {
    origin
        .and_then(|o| {
            tilo_failure::ignored!(
                "unparseable public origin is treated as non-loopback HTTPS",
                tilo_net::Url::parse(o).ok()
            )
        })
        .is_some_and(|u| u.scheme() == "http" && tilo_net::secure_origin(&u))
}

fn state_from_authorize_url(authorize_url: &str) -> Option<String> {
    tilo_failure::ignored!(
        "authorize URL without parseable query falls back to unscoped cookie name",
        tilo_net::Url::parse(authorize_url).ok()
    )?
    .query_pairs()
    .find(|(k, _)| k == "state")
    .map(|(_, v)| v.into_owned())
    .filter(|s| !s.is_empty())
}

fn state_tag(state: &str) -> String {
    state
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(STATE_TAG_LEN)
        .collect()
}

fn cookie_name_for(state: Option<&str>, plain_loopback: bool) -> String {
    let base = if plain_loopback {
        DEV_COOKIE_NAME
    } else {
        SECURE_COOKIE_NAME
    };
    match state.map(state_tag).filter(|t| !t.is_empty()) {
        Some(tag) => format!("{base}-{tag}"),
        None => base.to_owned(),
    }
}

fn cookie_header(name: &str, value: &str, max_age: u32, plain_loopback: bool) -> String {
    let secure = if plain_loopback { "" } else { " Secure;" };
    format!("{name}={value}; HttpOnly;{secure} SameSite=Lax; Path=/; Max-Age={max_age}")
}

fn valid_ticket(ticket: &str) -> bool {
    !ticket.is_empty()
        && ticket.len() <= MAX_TICKET_LEN
        && ticket
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for value in headers.get_all(header::COOKIE) {
        let Ok(raw) = value.to_str() else {
            tracing::warn!("ignoring non-UTF-8 Cookie header on OAuth callback");
            continue;
        };
        for pair in raw.split(';') {
            if let Some((k, v)) = pair.trim().split_once('=')
                && k.trim() == name
            {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
    }
    None
}

#[derive(Default)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    iss: Option<String>,
    error: Option<String>,
    duplicate: bool,
}

fn parse_query(raw_query: Option<&str>) -> CallbackQuery {
    let mut out = CallbackQuery::default();
    let Some(parsed) = raw_query.and_then(|q| {
        tilo_failure::ignored!(
            "unparseable callback query yields empty CallbackQuery and 400 response",
            tilo_net::Url::parse(&format!("https://callback.invalid/?{q}")).ok()
        )
    }) else {
        return out;
    };
    for (key, value) in parsed.query_pairs() {
        let slot = match key.as_ref() {
            "code" => &mut out.code,
            "state" => &mut out.state,
            "iss" => &mut out.iss,
            "error" => &mut out.error,
            _ => continue,
        };
        if slot.is_some() {
            out.duplicate = true;
        } else {
            *slot = Some(value.into_owned());
        }
    }
    out
}

fn with_security_headers(mut resp: Response<Body>) -> Response<Body> {
    let h = resp.headers_mut();
    h.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    h.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    resp
}

fn html_response(
    code: StatusCode,
    (h1, p): (&str, &str),
    set_cookie: Option<&str>,
) -> Response<Body> {
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Tilo</title>\
         <style>body{{font-family:-apple-system,BlinkMacSystemFont,sans-serif;margin:0;min-height:100vh;\
         display:grid;place-items:center;background:#111317;color:#f3f4f6}}\
         @media(prefers-color-scheme:light){{body{{background:#f7f7f8;color:#111317}}}}\
         main{{max-width:380px;padding:28px 24px;text-align:center}}\
         h1{{font-size:20px;font-weight:600;margin:0 0 8px}}\
         p{{font-size:14px;opacity:.75;margin:0;line-height:1.5}}</style>\
         </head><body><main><h1>{h1}</h1><p>{p}</p></main></body></html>"
    );
    let mut resp = reply(code, body.into_bytes());
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static(CSP_VALUE),
    );
    if let Some(cookie) = set_cookie
        && let Ok(val) = header::HeaderValue::from_str(cookie)
    {
        h.insert(header::SET_COOKIE, val);
    }
    with_security_headers(resp)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use ed25519_dalek::SigningKey;
    use http_body_util::BodyExt as _;
    use tilo_lock::MutexRecover as _;
    use tilo_server_protocol::config::ServerConfig;
    use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList, sign_device_cert};

    use super::*;
    use crate::device::keep::server::{KeptServer, ServerIdentity};
    use crate::device::keep::web::{TlsSource, WebConfig};

    #[derive(Default)]
    struct TestOAuthBackend {
        origin: Mutex<Option<String>>,
        seq: AtomicU64,
        tickets: Mutex<HashMap<String, (String, String)>>,
        states: Mutex<HashMap<String, String>>,
    }

    impl TestOAuthBackend {
        fn set_origin(&self, origin: String) {
            *self.origin.lock_recover() = Some(origin);
        }

        fn begin(&self) -> String {
            let n = self.seq.fetch_add(1, Ordering::SeqCst);
            let ticket = format!("ticket-{n}-abc");
            let state = format!("state{n}XYZ987654321");
            let nonce = format!("nonce-{n}-secret");
            let authorize =
                format!("https://issuer.example/authorize?response_type=code&state={state}");
            self.tickets
                .lock_recover()
                .insert(ticket.clone(), (authorize, nonce.clone()));
            self.states.lock_recover().insert(state, nonce);
            format!("/peer/v1/oauth/start/{ticket}")
        }
    }

    impl HostedOAuthBackend for TestOAuthBackend {
        fn public_origin(&self) -> Option<String> {
            self.origin.lock_recover().clone()
        }

        fn consume_start_ticket(&self, ticket: &str) -> Option<(String, String)> {
            self.tickets.lock_recover().remove(ticket)
        }

        fn complete_callback<'a>(
            &'a self,
            callback: HostedOAuthCallback<'a>,
        ) -> Pin<Box<dyn Future<Output = Result<HostedOAuthOutcome, String>> + Send + 'a>> {
            let result = (|| {
                let expected = self
                    .states
                    .lock_recover()
                    .remove(callback.state)
                    .ok_or_else(|| "unknown state".to_owned())?;
                if callback.browser_nonce != Some(expected.as_str()) {
                    return Err("browser nonce mismatch".to_owned());
                }
                if callback.error.is_some() {
                    return Ok(HostedOAuthOutcome::Cancelled);
                }
                if callback.code.is_some() {
                    Ok(HostedOAuthOutcome::SignedIn)
                } else {
                    Err("missing code".to_owned())
                }
            })();
            Box::pin(std::future::ready(result))
        }
    }

    fn hdr<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
        h.get(name).and_then(|v| v.to_str().ok())
    }

    fn test_identity() -> ServerIdentity {
        let root = SigningKey::from_bytes(&[1; 32]);
        let key = SigningKey::from_bytes(&[2; 32]);
        let mut cert = DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key.verifying_key().to_bytes(),
            device_label: "oauth test".into(),
            capabilities: DeviceCapabilities::member(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        sign_device_cert(&mut cert, &root).unwrap();
        ServerIdentity {
            user_public_key: cert.user_public_key,
            device_signing_key: key,
            device_cert: cert,
            revocations: RevocationList::new(),
        }
    }

    async fn send_http(
        addr: SocketAddr,
        method: &str,
        target: &str,
        cookie: Option<&str>,
    ) -> (StatusCode, HeaderMap, String) {
        let mut req = Request::builder()
            .method(method)
            .uri(target)
            .header(header::HOST, "localhost")
            .header(header::ORIGIN, "https://allowed.example");
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tcp))
                .await
                .unwrap();
        tokio::spawn(conn);
        let resp = tilo_test_env::within(
            "HTTP reply",
            sender.send_request(
                req.body(http_body_util::Full::new(bytes::Bytes::new()))
                    .unwrap(),
            ),
        )
        .await
        .unwrap();
        let (parts, body) = resp.into_parts();
        let bytes = body.collect().await.unwrap().to_bytes();
        (
            parts.status,
            parts.headers,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    fn assert_strict_html(h: &HeaderMap) {
        for (k, v) in [
            ("content-type", Some("text/html; charset=utf-8")),
            ("cache-control", Some("no-store")),
            ("referrer-policy", Some("no-referrer")),
            ("x-content-type-options", Some("nosniff")),
            ("content-security-policy", Some(CSP_VALUE)),
            ("access-control-allow-origin", None),
        ] {
            assert_eq!(hdr(h, k), v, "{k}");
        }
    }

    async fn start_flow(
        backend: &TestOAuthBackend,
        addr: SocketAddr,
        prefix: &str,
    ) -> (String, String, HeaderMap) {
        let path = backend.begin();
        let (st, hdrs, _) = send_http(addr, "GET", &path, None).await;
        assert_eq!(st, StatusCode::FOUND);
        let (name, nonce) = hdr(&hdrs, "set-cookie")
            .unwrap()
            .split_once(';')
            .unwrap()
            .0
            .split_once('=')
            .unwrap();
        let state = tilo_net::Url::parse(hdr(&hdrs, "location").unwrap())
            .unwrap()
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .into_owned();
        assert_eq!(name, format!("{prefix}-{}", state_tag(&state)));
        (format!("{name}={nonce}"), state, hdrs)
    }

    #[test]
    fn cookie_flags_and_query_parsing_are_strict() {
        for (o, want) in [
            (None, false),
            (Some("https://eu1.tilo.sh"), false),
            (Some("https://127.0.0.1:8443"), false),
            (Some("http://evil.example"), false),
            (Some("http://127.0.0.1:24500"), true),
            (Some("http://localhost:24500"), true),
        ] {
            assert_eq!(is_plain_loopback_origin(o), want, "{o:?}");
        }
        assert_eq!(
            cookie_header(SECURE_COOKIE_NAME, "abc", 600, false),
            "__Host-tilo-oauth=abc; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=600"
        );
        assert_eq!(
            cookie_header(DEV_COOKIE_NAME, "abc", 600, true),
            "tilo-oauth=abc; HttpOnly; SameSite=Lax; Path=/; Max-Age=600"
        );
        assert_eq!(
            cookie_header(SECURE_COOKIE_NAME, "", 0, false),
            "__Host-tilo-oauth=; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=0"
        );
        assert_eq!(
            cookie_header(DEV_COOKIE_NAME, "", 0, true),
            "tilo-oauth=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0"
        );
        let mut h = HeaderMap::new();
        h.append(header::COOKIE, header::HeaderValue::from_static("other=1"));
        h.append(
            header::COOKIE,
            header::HeaderValue::from_static("__Host-tilo-oauth=nonce-42; trailing=2"),
        );
        assert_eq!(
            (
                extract_cookie(&h, SECURE_COOKIE_NAME).as_deref(),
                extract_cookie(&h, DEV_COOKIE_NAME)
            ),
            (Some("nonce-42"), None)
        );
        assert!(parse_query(Some("state=a&state=b&code=c")).duplicate);
    }

    #[tokio::test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated hosted OAuth HTTP security and cookie lifecycle test"
    )]
    async fn oauth_http_enforces_security_headers_csrf_method_cancel_and_cookies() {
        let state = tempfile::tempdir().unwrap();
        let backend = Arc::new(TestOAuthBackend::default());
        let server = KeptServer::start(
            test_server::on_loopback_relay(ServerConfig::loopback()),
            state.path().into(),
            test_identity(),
        )
        .await
        .unwrap();
        server.set_hosted_oauth(Arc::clone(&backend) as Arc<dyn HostedOAuthBackend>);
        let handle = server
            .serve_web(WebConfig {
                listen: "127.0.0.1:0".parse().unwrap(),
                tls: TlsSource::Local {
                    hosts: vec!["localhost".into()],
                    store: None,
                },
                allowed_origins: vec!["https://allowed.example".into()],
                plain_listen: Some("127.0.0.1:0".parse().unwrap()),
                fetch_proxy: None,
                site: None,
            })
            .await
            .unwrap();
        let addr = SocketAddr::from((
            std::net::Ipv4Addr::LOCALHOST,
            tilo_net::Url::parse(handle.plain_origin.as_deref().unwrap())
                .unwrap()
                .port()
                .unwrap(),
        ));

        for mode in ["missing", "wrong", "dev-prefix"] {
            let (pair, st, sh) = start_flow(&backend, addr, SECURE_COOKIE_NAME).await;
            let nonce = pair.split_once('=').unwrap().1;
            let sc = hdr(&sh, "set-cookie").unwrap();
            assert!(
                sc.contains("HttpOnly")
                    && sc.contains("Secure")
                    && sc.contains("SameSite=Lax")
                    && sc.contains("Max-Age=600")
            );
            assert_eq!(
                (
                    hdr(&sh, "cache-control"),
                    hdr(&sh, "access-control-allow-origin")
                ),
                (Some("no-store"), None)
            );
            let wrong = format!("{SECURE_COOKIE_NAME}-{}=forged", state_tag(&st));
            let dev = format!("{DEV_COOKIE_NAME}-{}={nonce}", state_tag(&st));
            let c = match mode {
                "missing" => None,
                "wrong" => Some(wrong.as_str()),
                _ => Some(dev.as_str()),
            };
            let (code, h, _) = send_http(
                addr,
                "GET",
                &format!("/peer/v1/oauth/callback?code=c&state={st}"),
                c,
            )
            .await;
            assert_eq!(code, StatusCode::BAD_REQUEST, "{mode}");
            assert_strict_html(&h);
            assert!(hdr(&h, "set-cookie").unwrap().contains("Max-Age=0"));
        }

        // Valid signed-in callback succeeds and clears cookie.
        let (pair, st, _) = start_flow(&backend, addr, SECURE_COOKIE_NAME).await;
        let (code, h, body) = send_http(
            addr,
            "GET",
            &format!("/peer/v1/oauth/callback?code=ok-code&state={st}"),
            Some(&pair),
        )
        .await;
        assert!(code == StatusCode::OK && body.contains("signed in"));
        assert_strict_html(&h);

        // Cancelled callback redacts raw OAuth error parameter.
        let (pair, st, _) = start_flow(&backend, addr, SECURE_COOKIE_NAME).await;
        let (code, h, body) = send_http(
            addr,
            "GET",
            &format!("/peer/v1/oauth/callback?error=access_denied_sentinel&state={st}"),
            Some(&pair),
        )
        .await;
        assert!(code == StatusCode::OK && body.contains("cancelled") && !body.contains("sentinel"));
        assert_strict_html(&h);

        // Concurrent flows get distinct state-scoped cookies and both succeed.
        let (ca, sa, _) = start_flow(&backend, addr, SECURE_COOKIE_NAME).await;
        let (cb, sb, _) = start_flow(&backend, addr, SECURE_COOKIE_NAME).await;
        assert_ne!(ca.split_once('=').unwrap().0, cb.split_once('=').unwrap().0);
        let both = format!("{ca}; {cb}");
        for s in [&sa, &sb] {
            let (c, h, _) = send_http(
                addr,
                "GET",
                &format!("/peer/v1/oauth/callback?error=cancel&state={s}"),
                Some(&both),
            )
            .await;
            assert_eq!(c, StatusCode::OK);
            assert_strict_html(&h);
        }

        // HTTPS CIMD document.
        backend.set_origin("https://tilo.example:24500".into());
        let (code, h, cimd_body) = send_http(addr, "GET", "/peer/v1/oauth/client.json", None).await;
        assert_eq!(
            (code, hdr(&h, "content-type")),
            (StatusCode::OK, Some("application/json; charset=utf-8"))
        );
        let cimd: serde_json::Value = serde_json::from_str(&cimd_body).unwrap();
        assert_eq!(
            cimd["client_id"],
            "https://tilo.example:24500/peer/v1/oauth/client.json"
        );
        assert_eq!(
            cimd["redirect_uris"][0],
            "https://tilo.example:24500/peer/v1/oauth/callback"
        );
        assert_eq!(cimd["token_endpoint_auth_method"], "none");

        // Non-GET rejected with 405 + Allow: GET + no CORS.
        let (code, h, _) = send_http(addr, "POST", "/peer/v1/oauth/callback", None).await;
        assert_eq!(
            (
                code,
                hdr(&h, "allow"),
                hdr(&h, "cache-control"),
                hdr(&h, "access-control-allow-origin")
            ),
            (
                StatusCode::METHOD_NOT_ALLOWED,
                Some("GET"),
                Some("no-store"),
                None
            )
        );

        // Plain loopback origin: CIMD returns 404, cookies omit Secure and use dev prefix.
        backend.set_origin(format!("http://127.0.0.1:{}", addr.port()));
        assert_eq!(
            send_http(addr, "GET", "/peer/v1/oauth/client.json", None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        let (dp, st, ds) = start_flow(&backend, addr, DEV_COOKIE_NAME).await;
        let dsc = hdr(&ds, "set-cookie").unwrap();
        assert!(
            dsc.starts_with(&format!("{DEV_COOKIE_NAME}-{}=", state_tag(&st)))
                && !dsc.contains("Secure")
        );
        let (code, h, _) = send_http(
            addr,
            "GET",
            &format!("/peer/v1/oauth/callback?error=cancel&state={st}"),
            Some(&dp),
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        assert_strict_html(&h);
        let cleared = hdr(&h, "set-cookie").unwrap();
        assert!(
            cleared.starts_with(&format!("{DEV_COOKIE_NAME}-{}=;", state_tag(&st)))
                && !cleared.contains("Secure")
                && cleared.contains("Max-Age=0")
        );

        drop(handle);
        server.shutdown().await;
    }
}
