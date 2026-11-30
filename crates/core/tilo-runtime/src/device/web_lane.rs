//! The web an app's process reaches: each request made here, by the device, as the app the
//! connection is, under that app's network grant and through that app's egress proxy.
//!
//! A tilolang app's process runs in a sandbox that holds no network of its own: its launch is
//! network-restricted, with no namespace to share and no proxy of its own. Its `web.get` and
//! `web.post` (and the API Tester's requests) go over the line the daemon handed that process
//! (`RemoteActionMessage::WebRequest`), and this lane makes them. What the app may reach is what
//! a launch of it would reach: its manifest's declaration narrowed by the grants of the workspace
//! it runs in ([`launcher::egress_proxy::egress_access`]), enforced by the same proxy a sandboxed
//! launch reaches the network through ([`LoopbackProxy`]), one per app and workspace, which
//! resolves each connection itself and keeps device-local addresses out unless the grant names
//! them.
//!
//! Which app a request is for is never read from the request. The daemon serves this lane on the
//! connection it made for one process and bound, when it started that process, to the app it
//! started it for ([`crate::seats::AppAt`]); every request on it is decided as that app. A
//! process runs one app's instances (`Processes::send` asserts it), and the code of the packages
//! that app uses, which run under its grants. So a compromised process reaches no grant but its
//! own app's.
//!
//! A page session of another person (a visitor at the workspace's public page, or another
//! member) runs in a process of its own, which the daemon hands a line that carries this lane
//! alone ([`WebOnly`]): decided as the same app in the workspace that published the page, but
//! reaching the public internet alone, whatever the grant names ([`Destinations::PublicOnly`]), so
//! a visitor never gains the device's place on its network. Each request is recorded with the
//! person it was made for ([`Actor`]).
//!
//! The decision holds for the whole request: each redirect is decided again before it is
//! followed, and while a request is open its app's grant is read again every [`REDECIDED`]; one
//! taken back or narrowed past the host ends it at once, in the words of the refusal.
//!
//! Everything a request on the device's own network had stays: dropping it stops it
//! (`WebCancel`, or the connection ending), it is bounded in time ([`MAX_WEB_WAIT_MS`]) and in
//! the body it reads ([`WebRequest::most`]), and its body streams to the app piece by piece,
//! never held here whole.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use launcher::egress_proxy::{Destinations, EgressDecision, EgressPolicy, LoopbackProxy, Refusal};
use tilo_action_line::frame_line;
use tilo_action_line_serve::{CallLanes, Take};
use tilo_actions::InvocationId;
use tilo_actions::remote::api::{
    ApiBytes, MAX_API_PIECE, MAX_WEB_REPLY, MAX_WEB_WAIT_MS, WebHead, WebRequest,
};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeRequest, Pending, RemoteActionMessage,
};
use tilo_lock::MutexRecover as _;

/// How often an open request's grant is read again: a grant taken back ends it within this.
pub(crate) const REDECIDED: Duration = Duration::from_millis(250);

/// How many redirects a request follows, each decided as the request was.
const MOST_REDIRECTS: usize = 10;

/// What an app may reach on the web from here, as a launch of it would: its name, as the person
/// reads it, and the outbound decision its manifest and the workspace's grants come to.
pub(crate) struct Reach {
    pub(crate) name: String,
    pub(crate) decision: EgressDecision,
}

/// What decides an app's [`Reach`] in a workspace, by the app's id: the device's installed apps
/// and the workspace's grants ([`crate::apps::Apps::web_reach`]). Its error is what the person
/// reads.
pub(crate) type Decides = Arc<dyn Fn(&str, &str) -> Result<Reach, String> + Send + Sync>;

/// Whom a request is made for, as its record names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Actor {
    /// The app's own process, for the device's person.
    App,
    /// The person at a page session of the app: a visitor, or another member. Never the owner
    /// of the device that makes the request.
    Viewer(String),
}

/// What became of one request, or one hop of it, as it is recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Used {
    /// The server answered with this status.
    Answered(u16),
    /// The device refused it, in these words.
    Refused(String),
    /// It was open and its grant ended it, in these words.
    Cut(String),
}

/// One record of the web an app reached: which app, in which workspace, for whom, which host,
/// and what became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WebUse {
    pub(crate) app: String,
    pub(crate) workspace: String,
    pub(crate) actor: Actor,
    pub(crate) host: String,
    pub(crate) used: Used,
}

/// Where each [`WebUse`] is recorded.
pub(crate) type Records = Arc<dyn Fn(WebUse) + Send + Sync>;

/// The egress proxies the device's web requests leave through, one per app, workspace and what
/// it reaches, each enforcing what that app may reach now; the trust a request's server is
/// verified against; and where each request is recorded.
pub(crate) struct WebFetches {
    proxies: Mutex<HashMap<(String, String, bool), Arc<LoopbackProxy>>>,
    /// The roots a server is trusted by instead of the system's alone: a test's, beside the
    /// system's. None outside tests.
    trust: Option<rustls::ClientConfig>,
    /// Whether a page session's requests count loopback as public: a test's own server. Never
    /// outside tests.
    test_loopback: bool,
    records: Records,
}

impl Default for WebFetches {
    fn default() -> Self {
        Self {
            proxies: Mutex::default(),
            trust: None,
            test_loopback: false,
            records: Arc::new(|used: WebUse| {
                tracing::info!(
                    target: "tilo::web",
                    app = %used.app,
                    workspace = %used.workspace,
                    actor = ?used.actor,
                    host = %used.host,
                    used = ?used.used,
                    "an app's web request"
                );
            }),
        }
    }
}

impl WebFetches {
    /// Fetches whose servers are trusted by `trust`, a test's beside the system's roots, whose
    /// page sessions reach the test's server on loopback, and whose requests are recorded to
    /// `records`.
    #[cfg(test)]
    pub(crate) fn trusting(trust: rustls::ClientConfig, records: Records) -> Self {
        Self {
            trust: Some(trust),
            test_loopback: true,
            records,
            ..Self::default()
        }
    }

    /// These fetches with a page session's requests reaching the public internet alone, as they
    /// do outside tests.
    #[cfg(test)]
    pub(crate) fn public_only(self) -> Self {
        Self {
            test_loopback: false,
            ..self
        }
    }

    /// Where `app`'s requests in `workspace` leave, reaching `public_only` the public internet
    /// alone: its proxy, started the first time and made to enforce `policy` from now on.
    fn proxy(
        &self,
        (app, workspace): (&str, &str),
        public_only: bool,
        policy: EgressPolicy,
    ) -> Result<SocketAddr, String> {
        let mut proxies = self.proxies.lock_recover();
        let key = (workspace.to_owned(), app.to_owned(), public_only);
        if let Some(proxy) = proxies.get(&key) {
            // A grant that changed cuts what the old one allowed; one that stayed cuts nothing.
            if proxy.policy() != policy {
                proxy.set_policy(policy);
            }
            return Ok(proxy.local_addr());
        }
        let destinations = if public_only {
            Destinations::PublicOnly {
                test_loopback: self.test_loopback,
            }
        } else {
            Destinations::AsGranted
        };
        let proxy = LoopbackProxy::start_reaching(policy, destinations)
            .map_err(|error| error.to_string())?;
        let at = proxy.local_addr();
        proxies.insert(key, Arc::new(proxy));
        drop(proxies);
        Ok(at)
    }

    /// Why the proxy of `app` in `workspace` refused `host` the last time it was asked for it.
    fn refusal(
        &self,
        (app, workspace): (&str, &str),
        public_only: bool,
        host: &str,
    ) -> Option<Refusal> {
        self.proxies
            .lock_recover()
            .get(&(workspace.to_owned(), app.to_owned(), public_only))
            .and_then(|proxy| proxy.refusal(host))
    }

    /// `app` in `workspace` reaches no network now: its proxies cut what they carry, and go.
    fn close(&self, app: &str, workspace: &str) {
        let mut proxies = self.proxies.lock_recover();
        for public_only in [false, true] {
            if let Some(proxy) =
                proxies.remove(&(workspace.to_owned(), app.to_owned(), public_only))
            {
                proxy.set_policy(EgressPolicy::none());
            }
        }
    }

    /// A client for one hop of a request through the proxy at `proxy`, bounded by `wait`. It
    /// follows no redirect: each is decided here before it is followed.
    fn client(&self, proxy: SocketAddr, wait: Duration) -> Result<tilo_net::Client, String> {
        let builder = tilo_net::Client::builder()
            .user_agent(concat!("tilo/", env!("CARGO_PKG_VERSION")))
            .timeout(wait)
            .redirects(tilo_net::Redirects::None)
            .through(proxy);
        let builder = match &self.trust {
            Some(trust) => builder.tls(trust.clone()),
            None => builder,
        };
        builder.build().map_err(|error| error.to_string())
    }
}

/// The host `url` names, lowercased and with an IPv6 address out of its brackets, when it is a
/// web address.
fn host_of(url: &tilo_net::Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?;
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    Some(host.to_ascii_lowercase())
}

/// One connection's binding: the app the daemon made it for, the workspace it decides in, whom
/// its requests are made for, and what decides, carries and records them.
struct Bound {
    app: String,
    workspace: String,
    actor: Actor,
    decides: Decides,
    fetches: Arc<WebFetches>,
}

impl Bound {
    /// A page session's line reaches the public internet alone.
    fn public_only(&self) -> bool {
        matches!(self.actor, Actor::Viewer(_))
    }

    fn record(&self, host: &str, used: Used) {
        (self.fetches.records)(WebUse {
            app: self.app.clone(),
            workspace: self.workspace.clone(),
            actor: self.actor.clone(),
            host: host.to_owned(),
            used,
        });
    }

    /// Why this connection's proxy refused `host` the last time it was asked for it.
    fn refusal(&self, host: &str) -> Option<Refusal> {
        self.fetches
            .refusal((&self.app, &self.workspace), self.public_only(), host)
    }

    /// The app's name as the person reads it, for a refusal that comes before its grant is read.
    fn name(&self) -> String {
        (self.decides)(&self.app, &self.workspace)
            .map_or_else(|_| self.app.clone(), |reach| reach.name)
    }

    /// Whether the app may reach `host` now, and through which proxy, with its name: why not, in
    /// the words the person reads, naming the app and the grant it lacks. Its proxy is made to
    /// enforce the grant as it stands, and closed when the app has no network left.
    fn judge(&self, host: &str) -> Result<(SocketAddr, String), String> {
        let (policy, name) = match self.verdict(host) {
            Ok(allowed) => allowed,
            Err((reason, network)) => {
                if !network {
                    self.fetches.close(&self.app, &self.workspace);
                }
                return Err(reason);
            }
        };
        let proxy = self
            .fetches
            .proxy((&self.app, &self.workspace), self.public_only(), policy)?;
        Ok((proxy, name))
    }

    /// Whether the app may reach `host` now: the policy its proxy enforces and its name, or why
    /// not and whether it still has any network.
    fn verdict(&self, host: &str) -> Result<(EgressPolicy, String), (String, bool)> {
        let reach = (self.decides)(&self.app, &self.workspace).map_err(|why| (why, true))?;
        let named = |key: &str| {
            crate::i18n::t_args(
                key,
                &[("app", reach.name.as_str().into()), ("host", host.into())],
            )
        };
        let policy = match reach.decision {
            // A declaration nobody granted reaches no host at all: the app lacks the network,
            // not one server.
            EgressDecision::Blocked => None,
            EgressDecision::Filtered(policy) if policy == EgressPolicy::none() => None,
            EgressDecision::Unrestricted => Some(EgressPolicy::Any),
            EgressDecision::Filtered(policy) => Some(policy),
        };
        let Some(policy) = policy else {
            return Err((named("web-no-network"), false));
        };
        // An address off the public internet that a page session names itself is refused here,
        // in words, whatever was granted; a name that resolves to one is dropped by the proxy,
        // which resolves it.
        if self.public_only()
            && host
                .parse::<IpAddr>()
                .is_ok_and(|ip| !launcher::egress_proxy::is_public(ip, self.fetches.test_loopback))
        {
            return Err((named("web-private-address"), true));
        }
        if !policy.permits(host) {
            return Err((named("web-host-not-granted"), true));
        }
        Ok((policy, reach.name))
    }

    /// [`Self::judge`] off the runtime's threads: it reads the app's manifest and the grants.
    async fn judged(self: &Arc<Self>, host: String) -> Result<(SocketAddr, String), String> {
        let bound = Arc::clone(self);
        tilo_rt::part()
            .spawn_blocking(move || bound.judge(&host))
            .await
            .map_err(|error| error.to_string())?
    }

    /// Why the app may no longer reach `host`, read off the runtime's threads, if it may not;
    /// nothing changes until the request is ended.
    async fn taken_back(self: &Arc<Self>, host: String) -> Option<String> {
        let bound = Arc::clone(self);
        tilo_rt::part()
            .spawn_blocking(move || bound.verdict(&host).err().map(|(why, _)| why))
            .await
            .ok()
            .flatten()
    }
}

/// A connection that carries web requests alone: the line of a page session's process, whose
/// every call is refused.
pub(crate) struct WebOnly;

/// Why a page session's line answers no call.
const WEB_ONLY: &str = "a page session's connection to this computer carries web requests alone";

impl ActionProvider for WebOnly {
    fn query(
        &self,
        _: &Caller,
        _: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Err(ActionCallError::Refused {
            reason: WEB_ONLY.to_owned(),
        }))
    }

    fn invoke(
        &self,
        _: &Caller,
        _: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        Pending::ready(Err(ActionCallError::Refused {
            reason: WEB_ONLY.to_owned(),
        }))
    }

    fn observe(&self, _: &Caller, _: &InvocationId) -> Option<InvocationState> {
        None
    }

    fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }
}

/// The web lane of one app's connection: the requests it asked that are still on their way.
pub(crate) struct WebLane {
    bound: Arc<Bound>,
    out: tilo_action_line_serve::shells::Out,
    running: Arc<Mutex<HashMap<u64, tokio::task::AbortHandle>>>,
}

/// What one request asks, as it is made again for each redirect.
struct Asked {
    method: tilo_net::Method,
    url: tilo_net::Url,
    host: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    deadline: Instant,
    wait: Duration,
}

/// How a request that reached no answer ended.
enum Unanswered {
    /// The device refused a hop, in these words.
    Refused(String),
    /// The server was not reached, in these words.
    Unreached(String),
}

impl WebLane {
    /// The lane of the connection the daemon made for `app`'s process in `workspace`, whose
    /// requests are made for `actor`.
    pub(crate) fn new(
        (app, workspace): (&str, &str),
        actor: Actor,
        (decides, fetches): (Decides, Arc<WebFetches>),
        out: tilo_action_line_serve::shells::Out,
    ) -> Self {
        Self {
            bound: Arc::new(Bound {
                app: app.to_owned(),
                workspace: workspace.to_owned(),
                actor,
                decides,
                fetches,
            }),
            out,
            running: Arc::default(),
        }
    }

    fn start(&self, correlation: u64, request: &WebRequest, body: &[u8]) -> Take {
        let bound = &self.bound;
        let refused = |host: &str, reason: String| {
            bound.record(host, Used::Refused(reason.clone()));
            Take::Answer(frame_line(RemoteActionMessage::WebResponse {
                correlation,
                result: Err(ActionCallError::Refused { reason }),
            }))
        };
        let parsed = tilo_net::Url::parse(&request.url)
            .ok()
            .and_then(|url| host_of(&url).map(|host| (url, host)));
        let Some((url, host)) = parsed else {
            let reason = crate::i18n::t_args(
                "web-bad-address",
                &[
                    ("app", bound.name().into()),
                    ("url", request.url.as_str().into()),
                ],
            );
            return refused(&request.url, reason);
        };
        let (proxy, name) = match bound.judge(&host) {
            Ok(judged) => judged,
            Err(reason) => return refused(&host, reason),
        };
        let Ok(method) = tilo_net::Method::from_bytes(request.method.as_bytes()) else {
            return refused(&host, format!("`{}` is no HTTP method", request.method));
        };
        let wait = Duration::from_millis(u64::from(request.wait_ms.clamp(1, MAX_WEB_WAIT_MS)));
        let now = Instant::now();
        let asked = Asked {
            method,
            url,
            host,
            headers: request.headers.clone(),
            body: body.to_vec(),
            deadline: now.checked_add(wait).unwrap_or(now),
            wait,
        };
        let most = request.most.min(MAX_WEB_REPLY);
        let (out, running, bound) = (
            Arc::clone(&self.out),
            Arc::clone(&self.running),
            Arc::clone(&self.bound),
        );
        // Held before the task can end, so an end that comes at once still takes its entry out.
        let mut held = self.running.lock_recover();
        let task = tilo_rt::part().spawn(async move {
            let said = |message| out(frame_line(message));
            // The host the request is at now, which a redirect moves.
            let at = Arc::new(Mutex::new(asked.host.clone()));
            let headed = AtomicBool::new(false);
            let made = fetch(
                &bound,
                (proxy, name),
                asked,
                &at,
                |message| {
                    if matches!(message, RemoteActionMessage::WebResponse { .. }) {
                        headed.store(true, Ordering::SeqCst);
                    }
                    said(message);
                },
                (correlation, most),
            );
            let cut = async {
                loop {
                    tokio::time::sleep(REDECIDED).await;
                    let host = at.lock_recover().clone();
                    if let Some(why) = bound.taken_back(host.clone()).await {
                        return (host, why);
                    }
                }
            };
            tokio::select! {
                () = made => {}
                (host, why) = cut => {
                    // Dropping the request's future dropped its connection. The proxy is told
                    // the grant as it stands now, which cuts what else the old one carried.
                    let _ = bound.judged(host.clone()).await;
                    bound.record(&host, Used::Cut(why.clone()));
                    said(if headed.load(Ordering::SeqCst) {
                        RemoteActionMessage::WebEnd { correlation, failed: Some(why) }
                    } else {
                        RemoteActionMessage::WebResponse {
                            correlation,
                            result: Err(ActionCallError::Refused { reason: why }),
                        }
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

/// Make `asked` through `proxy` as the app `name`, following each redirect `bound` admits, and
/// tell `said` its answer and body as [`WebLane`] answers them: `at` is the host it is at now.
async fn fetch(
    bound: &Arc<Bound>,
    (mut proxy, mut name): (SocketAddr, String),
    mut asked: Asked,
    at: &Mutex<String>,
    said: impl Fn(RemoteActionMessage) + Send + Sync,
    (correlation, most): (u64, u64),
) {
    let response = loop_hops(bound, (&mut proxy, &mut name), &mut asked, at).await;
    let response = match response {
        Ok(response) => response,
        Err(Unanswered::Refused(reason)) => {
            bound.record(&asked.host, Used::Refused(reason.clone()));
            return said(RemoteActionMessage::WebResponse {
                correlation,
                result: Err(ActionCallError::Refused { reason }),
            });
        }
        Err(Unanswered::Unreached(reason)) => {
            return said(RemoteActionMessage::WebResponse {
                correlation,
                result: Err(ActionCallError::Unavailable { reason }),
            });
        }
    };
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
    .map(|error| unreached(&name, &asked, &error));
    said(RemoteActionMessage::WebEnd {
        correlation,
        failed,
    });
}

/// Make `asked`, hop by hop: each redirect is decided as the first request was before it is
/// followed, and leaves through the proxy that decision names.
async fn loop_hops(
    bound: &Arc<Bound>,
    (proxy, name): (&mut SocketAddr, &mut String),
    asked: &mut Asked,
    at: &Mutex<String>,
) -> Result<tilo_net::Response, Unanswered> {
    let mut hops = 0;
    loop {
        let left = asked.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Unanswered::Unreached(unreached(
                name,
                asked,
                &tilo_net::NetError::Timeout,
            )));
        }
        let client = bound
            .fetches
            .client(*proxy, left)
            .map_err(Unanswered::Unreached)?;
        let mut request = client.request(asked.method.clone(), asked.url.as_str());
        for (header, value) in &asked.headers {
            request = request.header(header.as_str(), value.as_str());
        }
        if !asked.body.is_empty() {
            request = request.body(asked.body.clone());
        }
        let response = request.send().await.map_err(|error| {
            // The proxy says when it refused the host for what its name resolved to: the app
            // reads that in words, as a page session that names such an address does.
            match bound.refusal(&asked.host) {
                Some(Refusal::OffPublicInternet) => Unanswered::Refused(crate::i18n::t_args(
                    "web-private-address",
                    &[
                        ("app", name.as_str().into()),
                        ("host", asked.host.as_str().into()),
                    ],
                )),
                None => Unanswered::Unreached(unreached(name, asked, &error)),
            }
        })?;
        let status = response.status();
        bound.record(&asked.host, Used::Answered(status.as_u16()));
        let next = status
            .is_redirection()
            .then(|| response.headers().get(tilo_net::header::LOCATION))
            .flatten()
            .and_then(|location| location.to_str().ok())
            .and_then(|location| asked.url.join(location).ok());
        let Some(next) = next else {
            return Ok(response);
        };
        if hops == MOST_REDIRECTS {
            return Err(Unanswered::Unreached(crate::i18n::t_args(
                "web-too-many-redirects",
                &[
                    ("app", name.as_str().into()),
                    ("host", asked.host.as_str().into()),
                ],
            )));
        }
        let Some(host) = host_of(&next) else {
            return Err(Unanswered::Refused(crate::i18n::t_args(
                "web-bad-address",
                &[("app", name.as_str().into()), ("url", next.as_str().into())],
            )));
        };
        let (judged, named) = bound.judged(host.clone()).await.map_err(|reason| {
            asked.host.clone_from(&host);
            Unanswered::Refused(reason)
        })?;
        (*proxy, *name) = (judged, named);
        // A redirect after a form asks again with GET, as browsers do; one to another origin
        // carries none of the first one's credentials.
        if status == tilo_net::StatusCode::SEE_OTHER
            || (matches!(status.as_u16(), 301 | 302) && asked.method == tilo_net::Method::POST)
        {
            asked.method = tilo_net::Method::GET;
            asked.body.clear();
            asked.headers.retain(|(header, _)| {
                !header.eq_ignore_ascii_case("content-type")
                    && !header.eq_ignore_ascii_case("content-length")
            });
        }
        if next.origin() != asked.url.origin() {
            asked.headers.retain(|(header, _)| {
                !["authorization", "cookie", "proxy-authorization"]
                    .iter()
                    .any(|secret| header.eq_ignore_ascii_case(secret))
            });
        }
        asked.url = next;
        asked.host.clone_from(&host);
        *at.lock_recover() = host;
        hops = hops.saturating_add(1);
    }
}

/// Why `asked` reached no answer from its server, as the app `name` reads it.
fn unreached(name: &str, asked: &Asked, error: &tilo_net::NetError) -> String {
    match error {
        tilo_net::NetError::Timeout => crate::i18n::t_args(
            "web-timed-out",
            &[
                ("app", name.into()),
                ("host", asked.host.as_str().into()),
                ("seconds", asked.wait.as_secs().to_string().into()),
            ],
        ),
        other => crate::i18n::t_args(
            "web-unreachable",
            &[
                ("app", name.into()),
                ("host", asked.host.as_str().into()),
                ("reason", other.to_string().into()),
            ],
        ),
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
