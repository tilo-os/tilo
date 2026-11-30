//! The web an app's process reaches: each request made here, by the device, as the app the
//! connection is, under that app's network grant and through that app's egress proxy.
//!
//! A tilolang app's process runs in a sandbox that holds no network of its own: its launch is
//! network-restricted, with no namespace to share and no proxy of its own. Its `web.get` and
//! `web.post` (and the API Tester's requests) go over the line the daemon handed that process
//! (`RemoteActionMessage::WebRequest`), and this lane makes them. What the app may reach is what
//! a launch of it would reach: its manifest's declaration narrowed by the person's grants
//! ([`launcher::egress_proxy::egress_access`]), enforced by the same proxy a sandboxed launch
//! reaches the network through ([`LoopbackProxy`]), one per app and workspace, which resolves
//! each connection itself and keeps device-local addresses out unless the grant names them.
//!
//! Which app a request is for is never read from the request. The daemon serves this lane on the
//! connection it made for one process and bound, when it started that process, to the app it
//! started it for ([`crate::seats::AppAt`]); every request on it is decided as that app. A
//! process runs one app's instances (`Processes::send` asserts it), and the code of the packages
//! that app uses, which run under its grants. So a compromised process reaches no grant but its
//! own app's.
//!
//! Everything a request on the device's own network had stays: dropping it stops it
//! (`WebCancel`, or the connection ending), it is bounded in time ([`MAX_WEB_WAIT_MS`]) and in
//! the body it reads ([`WebRequest::most`]), and its body streams to the app piece by piece,
//! never held here whole.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use launcher::egress_proxy::{EgressDecision, EgressPolicy, LoopbackProxy};
use tilo_action_line::frame_line;
use tilo_action_line_serve::{CallLanes, Take};
use tilo_actions::remote::api::{
    ApiBytes, MAX_API_PIECE, MAX_WEB_REPLY, MAX_WEB_WAIT_MS, WebHead, WebRequest,
};
use tilo_actions::remote::{ActionCallError, RemoteActionMessage};
use tilo_lock::MutexRecover as _;

/// What an app may reach on the web from here, as a launch of it would: its name, as the person
/// reads it, and the outbound decision its manifest and the person's grants come to.
pub(crate) struct Reach {
    pub(crate) name: String,
    pub(crate) decision: EgressDecision,
}

/// What decides an app's [`Reach`] in a workspace, by the app's id: the device's installed apps
/// and the workspace's grants ([`crate::apps::Apps::web_reach`]). Its error is what the person
/// reads.
pub(crate) type Decides = Arc<dyn Fn(&str, &str) -> Result<Reach, String> + Send + Sync>;

/// The egress proxies the device's web requests leave through, one per app and workspace, each
/// enforcing what that app may reach now; and the trust a request's server is verified against.
#[derive(Default)]
pub(crate) struct WebFetches {
    proxies: Mutex<HashMap<(String, String), Arc<LoopbackProxy>>>,
    /// The roots a server is trusted by instead of the system's alone: a test's, beside the
    /// system's. None outside tests.
    trust: Option<rustls::ClientConfig>,
}

impl WebFetches {
    /// Fetches whose servers are trusted by `trust`: a test's, beside the system's roots.
    #[cfg(test)]
    pub(crate) fn trusting(trust: rustls::ClientConfig) -> Self {
        Self {
            proxies: Mutex::default(),
            trust: Some(trust),
        }
    }

    /// Where `app`'s requests in `workspace` leave: its proxy, started the first time and made to
    /// enforce `policy` from now on.
    fn proxy(
        &self,
        app: &str,
        workspace: &str,
        policy: EgressPolicy,
    ) -> Result<SocketAddr, String> {
        let mut proxies = self.proxies.lock_recover();
        let key = (workspace.to_owned(), app.to_owned());
        if let Some(proxy) = proxies.get(&key) {
            // A grant that changed cuts what the old one allowed; one that stayed cuts nothing.
            if proxy.policy() != policy {
                proxy.set_policy(policy);
            }
            return Ok(proxy.local_addr());
        }
        let proxy = LoopbackProxy::start(policy).map_err(|error| error.to_string())?;
        let at = proxy.local_addr();
        proxies.insert(key, Arc::new(proxy));
        drop(proxies);
        Ok(at)
    }

    /// `app` in `workspace` reaches no network now: its proxy, if one runs, goes.
    fn close(&self, app: &str, workspace: &str) {
        self.proxies
            .lock_recover()
            .remove(&(workspace.to_owned(), app.to_owned()));
    }

    /// A client for one request through the proxy at `proxy`, bounded by `wait`.
    fn client(&self, proxy: SocketAddr, wait: Duration) -> Result<tilo_net::Client, String> {
        let builder = tilo_net::Client::builder()
            .user_agent(concat!("tilo/", env!("CARGO_PKG_VERSION")))
            .timeout(wait)
            .through(proxy);
        let builder = match &self.trust {
            Some(trust) => builder.tls(trust.clone()),
            None => builder,
        };
        builder.build().map_err(|error| error.to_string())
    }
}

/// The web lane of one app's connection: the requests it asked that are still on their way.
pub(crate) struct WebLane {
    app: String,
    workspace: String,
    decides: Decides,
    fetches: Arc<WebFetches>,
    out: tilo_action_line_serve::shells::Out,
    running: Arc<Mutex<HashMap<u64, tokio::task::AbortHandle>>>,
}

impl WebLane {
    /// The lane of the connection the daemon made for `app`'s process in `workspace`.
    pub(crate) fn new(
        (app, workspace): (&str, &str),
        decides: Decides,
        fetches: Arc<WebFetches>,
        out: tilo_action_line_serve::shells::Out,
    ) -> Self {
        Self {
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            decides,
            fetches,
            out,
            running: Arc::default(),
        }
    }

    /// Whether the app may make `request`, and through which proxy: why not, in the words the
    /// person reads, naming the app and the grant it lacks.
    fn admit(&self, request: &WebRequest) -> Result<(SocketAddr, String, String), String> {
        let reach = (self.decides)(&self.app, &self.workspace)?;
        let url = tilo_net::Url::parse(&request.url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
            .ok_or_else(|| {
                crate::i18n::t_args(
                    "web-bad-address",
                    &[
                        ("app", reach.name.as_str().into()),
                        ("url", request.url.as_str().into()),
                    ],
                )
            })?;
        let host = url;
        let policy = match reach.decision {
            // A declaration nobody granted reaches no host at all: the app lacks the network,
            // not one server.
            EgressDecision::Filtered(policy) if policy == EgressPolicy::none() => {
                self.fetches.close(&self.app, &self.workspace);
                return Err(crate::i18n::t_args(
                    "web-no-network",
                    &[("app", reach.name.as_str().into())],
                ));
            }
            EgressDecision::Blocked => {
                self.fetches.close(&self.app, &self.workspace);
                return Err(crate::i18n::t_args(
                    "web-no-network",
                    &[("app", reach.name.as_str().into())],
                ));
            }
            EgressDecision::Unrestricted => EgressPolicy::Any,
            EgressDecision::Filtered(policy) => policy,
        };
        if !policy.permits(&host) {
            return Err(crate::i18n::t_args(
                "web-host-not-granted",
                &[
                    ("app", reach.name.as_str().into()),
                    ("host", host.as_str().into()),
                ],
            ));
        }
        let proxy = self.fetches.proxy(&self.app, &self.workspace, policy)?;
        Ok((proxy, reach.name, host))
    }

    fn start(&self, correlation: u64, request: &WebRequest, body: &[u8]) -> Take {
        let refused = |reason: String| {
            Take::Answer(frame_line(RemoteActionMessage::WebResponse {
                correlation,
                result: Err(ActionCallError::Refused { reason }),
            }))
        };
        let (proxy, name, host) = match self.admit(request) {
            Ok(admitted) => admitted,
            Err(reason) => return refused(reason),
        };
        let wait = Duration::from_millis(u64::from(request.wait_ms.clamp(1, MAX_WEB_WAIT_MS)));
        let Ok(method) = tilo_net::Method::from_bytes(request.method.as_bytes()) else {
            return refused(format!("`{}` is no HTTP method", request.method));
        };
        let client = match self.fetches.client(proxy, wait) {
            Ok(client) => client,
            Err(reason) => return refused(reason),
        };
        let mut asked = client.request(method, &request.url);
        for (name, value) in &request.headers {
            asked = asked.header(name.as_str(), value.as_str());
        }
        if !body.is_empty() {
            asked = asked.body(body.to_vec());
        }
        let sent = asked.send();
        let most = request.most.min(MAX_WEB_REPLY);
        let (out, running) = (Arc::clone(&self.out), Arc::clone(&self.running));
        let unreached = move |error: &tilo_net::NetError| match error {
            tilo_net::NetError::Timeout => crate::i18n::t_args(
                "web-timed-out",
                &[
                    ("app", name.as_str().into()),
                    ("host", host.as_str().into()),
                    ("seconds", wait.as_secs().to_string().into()),
                ],
            ),
            other => crate::i18n::t_args(
                "web-unreachable",
                &[
                    ("app", name.as_str().into()),
                    ("host", host.as_str().into()),
                    ("reason", other.to_string().into()),
                ],
            ),
        };
        // Held before the task can end, so an end that comes at once still takes its entry out.
        let mut held = self.running.lock_recover();
        let task = tilo_rt::part().spawn(async move {
            let said = |message| out(frame_line(message));
            match sent.await {
                Err(error) => said(RemoteActionMessage::WebResponse {
                    correlation,
                    result: Err(ActionCallError::Unavailable {
                        reason: unreached(&error),
                    }),
                }),
                Ok(response) => {
                    said(RemoteActionMessage::WebResponse {
                        correlation,
                        result: Ok(head_of(&response)),
                    });
                    let failed = stream(response, most, |piece| {
                        said(RemoteActionMessage::ApiBody(ApiBytes {
                            correlation,
                            bytes: piece.to_vec(),
                        }));
                    })
                    .await
                    .err()
                    .map(|error| unreached(&error));
                    said(RemoteActionMessage::WebEnd {
                        correlation,
                        failed,
                    });
                }
            }
            running.lock_recover().remove(&correlation);
        });
        held.insert(correlation, task.abort_handle());
        drop(held);
        Take::Silent
    }
}

/// The status and headers `response` came with.
fn head_of(response: &tilo_net::Response) -> WebHead {
    let status = response.status();
    WebHead {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or_default().to_owned(),
        headers: response
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.as_str().to_owned(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect(),
    }
}

/// Hand `response`'s body to `piece` as it comes, in pieces of at most [`MAX_API_PIECE`] bytes,
/// up to one byte past `most`: that byte says the body was longer, and nothing more is read off
/// the server.
async fn stream(
    mut response: tilo_net::Response,
    most: u64,
    piece: impl Fn(&[u8]),
) -> Result<(), tilo_net::NetError> {
    let mut left = most.saturating_add(1);
    while left > 0 {
        let Some(chunk) = response.chunk().await? else {
            break;
        };
        let take = usize::try_from(left).unwrap_or(usize::MAX).min(chunk.len());
        for part in chunk.get(..take).unwrap_or_default().chunks(MAX_API_PIECE) {
            piece(part);
        }
        left = left.saturating_sub(take as u64);
    }
    Ok(())
}

impl CallLanes for WebLane {
    fn take(&self, message: &RemoteActionMessage) -> Take {
        match message {
            RemoteActionMessage::WebCancel { correlation } => {
                // Dropping the request's future drops its connection to the server.
                let running = self.running.lock_recover().remove(correlation);
                if let Some(running) = running {
                    running.abort();
                }
                Take::Silent
            }
            RemoteActionMessage::WebRequest { .. } => self.take_body(message, &[]),
            _ => Take::NotCall,
        }
    }

    fn take_body(&self, message: &RemoteActionMessage, body: &[u8]) -> Take {
        match message {
            RemoteActionMessage::WebRequest {
                correlation,
                request,
            } => self.start(*correlation, request, body),
            other => self.take(other),
        }
    }
}

impl Drop for WebLane {
    /// The connection ended: nobody reads what is still coming, so it stops.
    fn drop(&mut self) {
        for (_, running) in self.running.lock_recover().drain() {
            running.abort();
        }
    }
}
