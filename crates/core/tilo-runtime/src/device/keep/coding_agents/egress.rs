//! Universal host-side HTTP adapter for a machine worker's `"egress"` served endpoint.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tilo_server_protocol::WorkspaceId;

use super::{EndpointAnswer, EndpointHandler, EndpointRequest};

pub const CARRIER: &str = "egress-broker";
pub type OnApprovalNeeded = Arc<dyn Fn(&EgressApprovalNeeded) + Send + Sync>;
pub type OnSshApprovalNeeded = Arc<dyn Fn(&SshApprovalNeeded) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EgressEffect {
    Read,
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalReason {
    MutatingRequest,
    AuthenticatedRead,
    UnauthenticatedRead,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GatePolicy {
    pub allow_public_reads: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateCaller {
    pub person: [u8; 32],
    pub workspace: String,
    pub agent: String,
    pub agent_name: String,
    pub delegated_items: Option<BTreeSet<String>>,
}

impl GateCaller {
    #[must_use]
    pub fn may_use(&self, item_id: &str) -> bool {
        self.delegated_items
            .as_ref()
            .is_none_or(|allowed| allowed.contains(item_id))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EgressRequest {
    pub method: String,
    pub url: String,
    pub vault_item: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EgressResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressApprovalNeeded {
    pub effect: EgressEffect,
    pub reason: ApprovalReason,
    pub method: String,
    pub origin: String,
    pub path: String,
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_item: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateOutcome {
    Ok(EgressResponse),
    NeedsApproval(EgressApprovalNeeded),
    Refused { status: u16, reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshIdentityView {
    pub item_id: String,
    pub key_type: String,
    pub public_key_blob_base64: String,
    pub public_key_openssh: String,
    pub fingerprint_sha256: String,
    pub comment: String,
    pub places: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSignRequest {
    pub item_id: String,
    pub host: String,
    pub data_base64: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSignResponse {
    pub item_id: String,
    pub algorithm: String,
    pub signature_blob_base64: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshApprovalNeeded {
    pub item_id: String,
    pub place: String,
    pub digest: String,
    pub fingerprint_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshGateOutcome {
    Ok(SshSignResponse),
    NeedsApproval(SshApprovalNeeded),
    Refused { status: u16, reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevHttpAuthView {
    pub item_id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sent_in: String,
    pub places: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevAuthSummary {
    pub ssh_identities: Vec<SshIdentityView>,
    pub http_items: Vec<DevHttpAuthView>,
}

/// Host-side broker backend wired by `PersonServices` / `Workspaces` for credentialed
/// HTTP egress and vault-backed SSH dev-auth signing.
pub trait EgressGate: Send + Sync {
    fn delegated_items(
        &self,
        workspace_id: WorkspaceId,
        person: [u8; 32],
    ) -> Pin<Box<dyn Future<Output = Option<BTreeSet<String>>> + Send + '_>>;

    fn egress<'a>(
        &'a self,
        caller: &'a GateCaller,
        request: EgressRequest,
        policy: GatePolicy,
    ) -> Pin<Box<dyn Future<Output = GateOutcome> + Send + 'a>>;

    fn ssh_identities(&self, caller: &GateCaller) -> Vec<SshIdentityView>;

    fn dev_auth_summary(&self, caller: &GateCaller) -> DevAuthSummary;

    fn dev_auth_gitconfig(&self, caller: &GateCaller, base_url: &str) -> String;

    fn ssh_sign(&self, caller: &GateCaller, request: SshSignRequest) -> SshGateOutcome;
}

#[derive(Clone)]
pub struct EgressEndpointConfig {
    pub broker: Arc<dyn EgressGate>,
    pub runtime: tokio::runtime::Handle,
    pub workspace_id: Option<WorkspaceId>,
    pub caller: GateCaller,
    pub policy: GatePolicy,
    pub on_approval: Option<OnApprovalNeeded>,
    pub on_ssh_approval: Option<OnSshApprovalNeeded>,
}

#[derive(Deserialize)]
struct JsonCall {
    url: String,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: Option<String>,
}

/// Always `https` for domains/public IPs; `http` only for non-public literal IPs unless overridden.
fn scheme_for(authority: &str, headers: &[(String, String)]) -> &'static str {
    if headers
        .iter()
        .any(|(k, v)| k == "x-tilo-scheme" && v.trim().eq_ignore_ascii_case("https"))
    {
        return "https";
    }
    let non_public = tilo_failure::ignored!(
        "unparseable authority defaults safely to https scheme",
        tilo_net::Url::parse(&format!("https://{authority}/")).ok()
    )
    .and_then(|u| tilo_net::address::written_out(&u))
    .is_some_and(|ip| !tilo_net::address::is_public(ip));
    if non_public { "http" } else { "https" }
}

fn build_proxy_url(
    authority: &str,
    rest_path: &str,
    query: Option<&str>,
    headers: &[(String, String)],
) -> Result<String, String> {
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('\\')
        || authority.chars().any(char::is_whitespace)
    {
        return Err("invalid upstream host authority in egress proxy path".into());
    }
    let scheme = scheme_for(authority, headers);
    let mut url = format!(
        "{scheme}://{authority}/{}",
        rest_path.trim_start_matches('/')
    );
    if let Some(q) = query {
        url.push('?');
        url.push_str(q);
    }
    Ok(url)
}

fn parse_request(asked: &EndpointRequest, body: &[u8]) -> Result<EgressRequest, (u16, String)> {
    let (path, query) = asked
        .path
        .split_once('?')
        .map_or((asked.path.as_str(), None), |(p, q)| (p, Some(q)));
    if path == "/v1/call" {
        if !asked.method.eq_ignore_ascii_case("POST") {
            return Err((405, "/v1/call requires POST".into()));
        }
        let p: JsonCall = serde_json::from_slice(body)
            .map_err(|_| (400, "invalid JSON body for /v1/call".into()))?;
        return Ok(EgressRequest {
            method: p.method.unwrap_or_else(|| "GET".to_owned()),
            url: p.url,
            vault_item: p.key,
            headers: p.headers.into_iter().collect(),
            body: p.body.unwrap_or_default().into_bytes(),
        });
    }
    let (vault_item, tail) = if let Some(after) = path.strip_prefix("/v1/proxy/") {
        let Some((id, rest)) = after.split_once('/') else {
            return Err((
                400,
                "expected /v1/proxy/<vault_entry_id>/<host>[:<port>][/<path>]".into(),
            ));
        };
        if id.is_empty() {
            return Err((400, "missing vault item id in /v1/proxy/ path".into()));
        }
        (Some(id.to_owned()), rest)
    } else if let Some(after) = path.strip_prefix("/v1/public/") {
        (None, after)
    } else {
        return Err((
            404,
            "unknown egress route; use /v1/proxy/<item>/<host>/<path>, /v1/public/<host>/<path>, or POST /v1/call".into(),
        ));
    };
    let (authority, rest) = tail.split_once('/').unwrap_or((tail, ""));
    let url = build_proxy_url(authority, rest, query, &asked.headers).map_err(|r| (400, r))?;
    let headers = asked
        .headers
        .iter()
        .filter(|(k, _)| k != "x-tilo-scheme")
        .cloned()
        .collect();
    Ok(EgressRequest {
        method: asked.method.clone(),
        url,
        vault_item,
        headers,
        body: body.to_vec(),
    })
}

fn error_json(status: u16, code: &str, message: &str) -> EndpointAnswer {
    EndpointAnswer::json(status, &json!({ "error": code, "message": message }))
}

async fn refreshed_caller(cfg: &EgressEndpointConfig) -> GateCaller {
    let mut caller = cfg.caller.clone();
    if let Some(ws_id) = cfg.workspace_id {
        caller.delegated_items = cfg.broker.delegated_items(ws_id, caller.person).await;
    }
    caller
}

fn handle_dev_auth(
    cfg: &EgressEndpointConfig,
    path: &str,
    asked: &EndpointRequest,
    body: &[u8],
) -> Option<EndpointAnswer> {
    if !matches!(
        path,
        "/v1/ssh/identities" | "/v1/dev-auth" | "/v1/dev-auth/gitconfig" | "/v1/ssh/sign"
    ) {
        return None;
    }
    let caller = cfg.runtime.block_on(refreshed_caller(cfg));
    let broker = &cfg.broker;
    let is_get = asked.method.eq_ignore_ascii_case("GET");
    let ans = match path {
        "/v1/ssh/identities" if is_get => EndpointAnswer::json(
            200,
            &json!({ "identities": broker.ssh_identities(&caller) }),
        ),
        "/v1/dev-auth" if is_get => {
            EndpointAnswer::json(200, &json!(broker.dev_auth_summary(&caller)))
        }
        "/v1/dev-auth/gitconfig" if is_get => {
            let base = asked
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("host"))
                .map(|(_, v)| v.trim())
                .filter(|v| !v.is_empty())
                .map_or_else(|| "http://127.0.0.1".to_owned(), |h| format!("http://{h}"));
            EndpointAnswer::plain(200, &broker.dev_auth_gitconfig(&caller, &base))
        }
        "/v1/ssh/sign" if asked.method.eq_ignore_ascii_case("POST") => {
            let req = match serde_json::from_slice::<SshSignRequest>(body) {
                Ok(req) => req,
                Err(error) => {
                    tracing::warn!(%error, "invalid JSON body for /v1/ssh/sign");
                    return Some(error_json(
                        400,
                        "invalid_request",
                        "invalid JSON body for /v1/ssh/sign",
                    ));
                }
            };
            match broker.ssh_sign(&caller, req) {
                SshGateOutcome::Ok(resp) => EndpointAnswer::json(200, &json!(resp)),
                SshGateOutcome::NeedsApproval(need) => {
                    if let Some(hook) = &cfg.on_ssh_approval {
                        hook(&need);
                    }
                    EndpointAnswer::json(
                        403,
                        &json!({
                            "error": "approval_required", "kind": "ssh-sign",
                            "item_id": need.item_id, "place": need.place,
                            "digest": need.digest, "fingerprintSha256": need.fingerprint_sha256,
                            "message": format!("SSH signing for {} requires your person's approval.", need.place),
                        }),
                    )
                }
                SshGateOutcome::Refused { status, reason } => {
                    error_json(status, "refused", &reason)
                }
            }
        }
        "/v1/ssh/sign" => error_json(405, "invalid_request", "/v1/ssh/sign requires POST"),
        _ => error_json(405, "invalid_request", &format!("{path} requires GET")),
    };
    Some(ans)
}

#[must_use]
pub fn handler(config: EgressEndpointConfig) -> Arc<EndpointHandler> {
    Arc::new(move |asked, body, gone| {
        if gone.load(Ordering::SeqCst) {
            return error_json(499, "cancelled", "request cancelled");
        }
        let path = asked
            .path
            .split_once('?')
            .map_or(asked.path.as_str(), |(p, _)| p);
        if let Some(ans) = handle_dev_auth(&config, path, asked, body) {
            return ans;
        }
        let request = match parse_request(asked, body) {
            Ok(r) => r,
            Err((status, reason)) => return error_json(status, "invalid_request", &reason),
        };
        let outcome = config.runtime.block_on(async {
            let caller = refreshed_caller(&config).await;
            config.broker.egress(&caller, request, config.policy).await
        });
        match outcome {
            GateOutcome::Ok(mut resp) => {
                if resp.truncated {
                    resp.headers
                        .push(("x-tilo-truncated".to_owned(), "true".to_owned()));
                }
                EndpointAnswer {
                    status: resp.status,
                    headers: resp.headers,
                    body: resp.body,
                }
            }
            GateOutcome::NeedsApproval(need) => {
                if let Some(hook) = &config.on_approval {
                    hook(&need);
                }
                EndpointAnswer::json(
                    403,
                    &json!({
                        "error": "approval_required", "effect": need.effect, "reason": need.reason,
                        "method": need.method, "origin": need.origin, "path": need.path,
                        "digest": need.digest, "vaultItem": need.vault_item,
                        "message": approval_message(&need),
                    }),
                )
            }
            GateOutcome::Refused { status, reason } => error_json(status, "refused", &reason),
        }
    })
}

#[must_use]
pub fn approval_message(need: &EgressApprovalNeeded) -> String {
    let (prefix, suffix) = match need.reason {
        ApprovalReason::MutatingRequest => ("Mutating", "before anything is sent."),
        ApprovalReason::AuthenticatedRead => ("Authenticated", "or a lasting read leave."),
        ApprovalReason::UnauthenticatedRead => ("Outbound", "before anything is sent."),
    };
    format!(
        "{prefix} egress {} {}{} requires your person's approval {suffix}",
        need.method, need.origin, need.path
    )
}

#[must_use]
pub fn approval_words(agent_name: &str, need: &EgressApprovalNeeded) -> String {
    let auth = need
        .vault_item
        .as_ref()
        .map_or_else(String::new, |i| format!(" using vault key {i}"));
    format!(
        "May {agent_name} send {} {}{}{auth}? (request digest {})",
        need.method, need.origin, need.path, need.digest
    )
}

#[must_use]
pub fn ssh_approval_words(agent_name: &str, need: &SshApprovalNeeded) -> String {
    let fp = if need.fingerprint_sha256.is_empty() {
        String::new()
    } else {
        format!(" ({})", need.fingerprint_sha256)
    };
    format!(
        "May {agent_name} authenticate via SSH to {} using vault key {}{fp}? (digest {})",
        need.place, need.item_id, need.digest
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;

    use serde_json::Value;

    use super::*;

    struct FakeBroker {
        seen_egress: Mutex<Vec<EgressRequest>>,
        seen_ssh: Mutex<Vec<SshSignRequest>>,
    }

    impl FakeBroker {
        fn new() -> Self {
            Self {
                seen_egress: Mutex::default(),
                seen_ssh: Mutex::default(),
            }
        }
    }

    impl EgressGate for FakeBroker {
        fn delegated_items(
            &self,
            _workspace_id: WorkspaceId,
            _person: [u8; 32],
        ) -> Pin<Box<dyn Future<Output = Option<BTreeSet<String>>> + Send + '_>> {
            Box::pin(async { Some(BTreeSet::from(["gh-token".to_owned()])) })
        }

        fn egress<'a>(
            &'a self,
            caller: &'a GateCaller,
            request: EgressRequest,
            _policy: GatePolicy,
        ) -> Pin<Box<dyn Future<Output = GateOutcome> + Send + 'a>> {
            Box::pin(async move {
                self.seen_egress.lock().unwrap().push(request.clone());
                if request.method == "POST" {
                    return GateOutcome::NeedsApproval(EgressApprovalNeeded {
                        effect: EgressEffect::Outside,
                        reason: ApprovalReason::MutatingRequest,
                        method: request.method,
                        origin: "https://api.github.com".into(),
                        path: "/repos/tilo/push".into(),
                        digest: "deadbeef".into(),
                        vault_item: request.vault_item,
                    });
                }
                if request.url.contains("forbidden") {
                    return GateOutcome::Refused {
                        status: 403,
                        reason: "blocked by policy".into(),
                    };
                }
                GateOutcome::Ok(EgressResponse {
                    status: 200,
                    headers: vec![("x-caller-agent".into(), caller.agent.clone())],
                    body: format!("ok {}", request.url).into_bytes(),
                    truncated: request.url.contains("big"),
                })
            })
        }

        fn ssh_identities(&self, _caller: &GateCaller) -> Vec<SshIdentityView> {
            vec![SshIdentityView {
                item_id: "ssh-1".into(),
                key_type: "ssh-ed25519".into(),
                public_key_blob_base64: "AAAA".into(),
                public_key_openssh: "ssh-ed25519 AAAA tilo".into(),
                fingerprint_sha256: "SHA256:abc".into(),
                comment: "tilo".into(),
                places: vec!["github.com".into()],
            }]
        }

        fn dev_auth_summary(&self, caller: &GateCaller) -> DevAuthSummary {
            DevAuthSummary {
                ssh_identities: self.ssh_identities(caller),
                http_items: vec![DevHttpAuthView {
                    item_id: "gh-token".into(),
                    kind: "bearer".into(),
                    sent_in: "authorization".into(),
                    places: vec!["api.github.com".into()],
                }],
            }
        }

        fn dev_auth_gitconfig(&self, _caller: &GateCaller, base_url: &str) -> String {
            format!("[url \"{base_url}/v1/proxy/gh-token/github.com/\"]\n")
        }

        fn ssh_sign(&self, _caller: &GateCaller, request: SshSignRequest) -> SshGateOutcome {
            self.seen_ssh.lock().unwrap().push(request.clone());
            if request.host == "prod.example" {
                return SshGateOutcome::NeedsApproval(SshApprovalNeeded {
                    item_id: request.item_id,
                    place: request.host,
                    digest: "cafebabe".into(),
                    fingerprint_sha256: "SHA256:abc".into(),
                });
            }
            SshGateOutcome::Ok(SshSignResponse {
                item_id: request.item_id,
                algorithm: "ssh-ed25519".into(),
                signature_blob_base64: "c2ln".into(),
            })
        }
    }

    #[test]
    fn scheme_for_uses_http_only_for_non_public_literal_ips_unless_overridden() {
        for p in [
            "127.0.0.1:8080",
            "10.0.0.1",
            "100.64.0.1:443",
            "169.254.169.254",
            "192.168.1.5:3000",
            "[::1]:8080",
            "[fd00::1]",
            "[fe80::1]:80",
            "[::ffff:10.0.0.1]:8080",
        ] {
            assert_eq!(scheme_for(p, &[]), "http", "{p}");
        }
        for pub_h in [
            "8.8.8.8",
            "1.1.1.1:443",
            "[2606:4700:4700::1111]",
            "[2001:4860:4860::8888]:443",
            "api.github.com",
            "api.github.com:8443",
        ] {
            assert_eq!(scheme_for(pub_h, &[]), "https", "{pub_h}");
        }
        assert_eq!(
            scheme_for(
                "127.0.0.1:8443",
                &[("x-tilo-scheme".into(), "https".into())]
            ),
            "https"
        );
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated egress handler routing and approval test"
    )]
    fn egress_handler_routes_proxy_public_call_dev_auth_approvals_and_cancel() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let broker = Arc::new(FakeBroker::new());
        let approvals = Arc::new(Mutex::new(Vec::<String>::new()));
        let ssh_approvals = Arc::new(Mutex::new(Vec::<String>::new()));
        let a_hook = Arc::clone(&approvals);
        let s_hook = Arc::clone(&ssh_approvals);

        let h = handler(EgressEndpointConfig {
            broker: Arc::clone(&broker) as Arc<dyn EgressGate>,
            runtime: rt.handle().clone(),
            workspace_id: None,
            caller: GateCaller {
                person: [7; 32],
                workspace: "ws-1".into(),
                agent: "coder-1".into(),
                agent_name: "Coder".into(),
                delegated_items: None,
            },
            policy: GatePolicy::default(),
            on_approval: Some(Arc::new(move |n| {
                a_hook.lock().unwrap().push(approval_words("Coder", n));
            })),
            on_ssh_approval: Some(Arc::new(move |n| {
                s_hook.lock().unwrap().push(ssh_approval_words("Coder", n));
            })),
        });

        let live = AtomicBool::new(false);
        let gone = AtomicBool::new(true);

        // Cancellation short-circuits with 499.
        let cancelled = h(
            &EndpointRequest {
                method: "GET".into(),
                path: "/v1/public/api.github.com/zen".into(),
                headers: vec![],
            },
            b"",
            &gone,
        );
        assert_eq!(cancelled.status, 499);

        // /v1/proxy read + truncation header.
        let proxied = h(
            &EndpointRequest {
                method: "GET".into(),
                path: "/v1/proxy/gh-token/api.github.com/repos/tilo/big?page=2".into(),
                headers: vec![("accept".into(), "application/json".into())],
            },
            b"",
            &live,
        );
        assert_eq!(proxied.status, 200);
        assert!(
            proxied
                .headers
                .iter()
                .any(|(k, v)| k == "x-tilo-truncated" && v == "true")
        );
        assert_eq!(
            String::from_utf8(proxied.body).unwrap(),
            "ok https://api.github.com/repos/tilo/big?page=2"
        );

        // Mutating POST triggers 403 approval_required + hook.
        let need = h(
            &EndpointRequest {
                method: "POST".into(),
                path: "/v1/proxy/gh-token/api.github.com/repos/tilo/push".into(),
                headers: vec![],
            },
            br#"{"ref":"main"}"#,
            &live,
        );
        assert_eq!(need.status, 403);
        let body: Value = serde_json::from_slice(&need.body).unwrap();
        assert_eq!(body["error"], "approval_required");
        assert!(approvals.lock().unwrap()[0].contains("using vault key gh-token"));

        // /v1/call JSON endpoint & refusal.
        let refused = h(
            &EndpointRequest {
                method: "POST".into(),
                path: "/v1/call".into(),
                headers: vec![],
            },
            br#"{"url":"https://forbidden.example/x","method":"GET"}"#,
            &live,
        );
        assert_eq!(refused.status, 403);

        // Dev-auth endpoints & SSH signing.
        let ids = h(
            &EndpointRequest {
                method: "GET".into(),
                path: "/v1/ssh/identities".into(),
                headers: vec![],
            },
            b"",
            &live,
        );
        assert_eq!(ids.status, 200);
        let gitcfg = h(
            &EndpointRequest {
                method: "GET".into(),
                path: "/v1/dev-auth/gitconfig".into(),
                headers: vec![("Host".into(), "127.0.0.1:9999".into())],
            },
            b"",
            &live,
        );
        assert_eq!(gitcfg.status, 200);
        assert!(
            String::from_utf8(gitcfg.body)
                .unwrap()
                .contains("http://127.0.0.1:9999/v1/proxy/gh-token/github.com/")
        );

        let sign_ok = h(
            &EndpointRequest {
                method: "POST".into(),
                path: "/v1/ssh/sign".into(),
                headers: vec![],
            },
            &serde_json::to_vec(&SshSignRequest {
                item_id: "ssh-1".into(),
                host: "github.com".into(),
                data_base64: "aGk=".into(),
            })
            .unwrap(),
            &live,
        );
        assert_eq!(sign_ok.status, 200);

        let sign_need = h(
            &EndpointRequest {
                method: "POST".into(),
                path: "/v1/ssh/sign".into(),
                headers: vec![],
            },
            &serde_json::to_vec(&SshSignRequest {
                item_id: "ssh-1".into(),
                host: "prod.example".into(),
                data_base64: "aGk=".into(),
            })
            .unwrap(),
            &live,
        );
        assert_eq!(sign_need.status, 403);
        assert!(ssh_approvals.lock().unwrap()[0].contains("SHA256:abc"));

        // Bad authority and wrong method rejected.
        let bad = h(
            &EndpointRequest {
                method: "GET".into(),
                path: "/v1/public/user@evil.example/x".into(),
                headers: vec![],
            },
            b"",
            &live,
        );
        assert_eq!(bad.status, 400);
        let bad_method = h(
            &EndpointRequest {
                method: "GET".into(),
                path: "/v1/call".into(),
                headers: vec![],
            },
            b"",
            &live,
        );
        assert_eq!(bad_method.status, 405);
    }
}
