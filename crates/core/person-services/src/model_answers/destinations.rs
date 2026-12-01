//! Per-workspace model data-destination policy enforcement.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use agent_provider_config::{EndpointLocation, ProviderConfig, ProviderProfile};
use serde::{Deserialize, Serialize};
use tilo_lock::RwLockRecover as _;
use tilo_server_protocol::WorkspaceId;

const DIRECTORY: &str = "workspace-destinations";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DestinationPolicy {
    #[default]
    Any,
    NoneOutsideServer,
    Only(Vec<AllowedDestination>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AllowedDestination {
    ThisServer,
    PrivateNetwork,
    Provider(String),
    Endpoint(String),
}

impl AllowedDestination {
    #[must_use]
    pub fn matches(&self, profile: &ProviderProfile) -> bool {
        let Some(loc) = EndpointLocation::of_endpoint(&profile.endpoint) else {
            return false;
        };
        match self {
            Self::ThisServer => loc == EndpointLocation::ThisDevice,
            Self::PrivateNetwork => loc == EndpointLocation::PrivateNetwork,
            Self::Provider(n) => {
                let w = n.trim();
                !w.is_empty()
                    && (profile.id.eq_ignore_ascii_case(w)
                        || profile.display_label().eq_ignore_ascii_case(w))
            }
            Self::Endpoint(p) => endpoint_matches(&profile.endpoint, p, loc),
        }
    }

    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::ThisServer => "this server".to_owned(),
            Self::PrivateNetwork => "private network".to_owned(),
            Self::Provider(n) | Self::Endpoint(n) => n.trim().to_owned(),
        }
    }
}

impl DestinationPolicy {
    #[must_use]
    pub fn permits(&self, profile: &ProviderProfile) -> bool {
        match self {
            Self::Any => true,
            Self::NoneOutsideServer => {
                EndpointLocation::of_endpoint(&profile.endpoint)
                    == Some(EndpointLocation::ThisDevice)
            }
            Self::Only(allowed) => allowed.iter().any(|r| r.matches(profile)),
        }
    }

    #[must_use]
    pub(super) fn allowed_alternatives(
        &self,
        config: &ProviderConfig,
        reachable: impl Fn(&ProviderProfile) -> bool,
    ) -> Vec<String> {
        let (mut alts, mut linked) = (Vec::new(), Vec::new());
        for p in config
            .profiles
            .iter()
            .filter(|p| p.enabled && reachable(p) && self.permits(p))
        {
            linked.push(p);
            push_unique(&mut alts, p.display_label().to_owned());
        }
        match self {
            Self::Any => {}
            Self::NoneOutsideServer if !linked.is_empty() => {}
            Self::NoneOutsideServer => push_unique(&mut alts, "this server".to_owned()),
            Self::Only(allowed) => {
                for r in allowed {
                    if !linked.iter().any(|p| r.matches(p)) {
                        let l = r.describe();
                        if !l.is_empty() {
                            push_unique(&mut alts, l);
                        }
                    }
                }
            }
        }
        alts
    }
}

#[must_use]
pub(super) fn sanitize_destination(endpoint: &str) -> String {
    let trimmed = endpoint.trim();
    match tilo_net::Url::parse(trimmed) {
        Ok(u) => {
            if let Some(d) = normalized_domain(&u) {
                return match u.port() {
                    Some(p) => format!("{}://{d}:{p}", u.scheme()),
                    None => format!("{}://{d}", u.scheme()),
                };
            }
        }
        Err(error) => tracing::warn!(%error, "provider endpoint is not a valid URL"),
    }
    trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn push_unique(items: &mut Vec<String>, cand: String) {
    if !items.iter().any(|e| e.eq_ignore_ascii_case(&cand)) {
        items.push(cand);
    }
}

fn normalized_domain(url: &tilo_net::Url) -> Option<String> {
    url.host_str()
        .map(|n| n.trim_end_matches('.').to_ascii_lowercase())
}

fn endpoint_matches(endpoint: &str, pattern: &str, location: EndpointLocation) -> bool {
    let t = pattern.trim();
    if t.is_empty() {
        return false;
    }
    let Ok(act) = tilo_net::Url::parse(endpoint.trim()) else {
        return false;
    };
    let Some(act_dom) = normalized_domain(&act) else {
        return false;
    };
    if t.contains("://") {
        let Ok(exp) = tilo_net::Url::parse(t) else {
            return false;
        };
        let Some(exp_dom) = normalized_domain(&exp) else {
            return false;
        };
        if act.scheme() != exp.scheme()
            || act_dom != exp_dom
            || act.port_or_known_default() != exp.port_or_known_default()
        {
            return false;
        }
        let (ep, ap) = (
            exp.path().trim_end_matches('/'),
            act.path().trim_end_matches('/'),
        );
        ep.is_empty() || ap == ep || ap.strip_prefix(ep).is_some_and(|r| r.starts_with('/'))
    } else {
        let Ok(exp) = tilo_net::Url::parse(&format!("https://{t}")) else {
            return false;
        };
        normalized_domain(&exp).is_some_and(|ed| act_dom == ed)
            && exp
                .port()
                .is_none_or(|p| act.port_or_known_default() == Some(p))
            && (location != EndpointLocation::Hosted || act.scheme() == "https")
    }
}

#[derive(Default)]
pub(super) struct Store {
    policies: RwLock<BTreeMap<WorkspaceId, DestinationPolicy>>,
}

impl Store {
    pub(super) fn set(
        &self,
        dir: &Path,
        ws: WorkspaceId,
        policy: DestinationPolicy,
    ) -> io::Result<()> {
        let (mut policies, path) = (self.policies.write_recover(), policy_path(dir, &ws));
        if policy == DestinationPolicy::Any {
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(e);
            }
            policies.remove(&ws);
            return Ok(());
        }
        tilo_files::native::atomic::write_private(
            &path,
            &serde_json::to_vec(&policy).map_err(io::Error::other)?,
        )?;
        policies.insert(ws, policy);
        Ok(())
    }

    pub(super) fn get(&self, dir: &Path, ws: &WorkspaceId) -> io::Result<DestinationPolicy> {
        let cached = self.policies.read_recover().get(ws).cloned();
        if let Some(c) = cached {
            return Ok(c);
        }
        let bytes = match std::fs::read(policy_path(dir, ws)) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(DestinationPolicy::Any),
            Err(e) => return Err(e),
        };
        let policy: DestinationPolicy = serde_json::from_slice(&bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.policies.write_recover().insert(*ws, policy.clone());
        Ok(policy)
    }
}

fn policy_path(dir: &Path, workspace: &WorkspaceId) -> PathBuf {
    dir.join(DIRECTORY).join(format!("{workspace}.json"))
}
