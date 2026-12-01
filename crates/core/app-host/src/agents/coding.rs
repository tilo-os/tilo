//! Coding-agent host port, harness registry, egress/SSH answer carrier, and session manager.
//!
//! Concrete machine/worktree runners (e.g. in `tilo-runtime` or `tilo-server`) implement
//! [`CodingHost`] and wire it onto [`super::ServerAgents::with_coding`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tilo_lock::MutexRecover as _;
use tilo_person_services::PersonServices;
use tilo_person_services::asking::kept_asks::KeptAsk;
use tilo_workspace_service::workspaces::Workspaces;

use super::asks::{Answered, Carried, Carries};
use super::supervision::drift::{DriftSignal, DriftWatch};

pub const EGRESS_WAY: &str = "egress";
pub const CODING_PROVIDER: &str = "tilo.coding";
pub const CODING_START: &str = "start";
pub const NO_TURN: &str = "This agent has no turn going: it acts only while it answers a message.";

pub const DEV_AUTH_EGRESS_INSTRUCTION: &str = "\
Server-brokered developer credentials are available through $TILO_EGRESS_URL without exposing raw \
keys or tokens: GET $TILO_EGRESS_URL/v1/dev-auth lists available vault-backed SSH identities and \
HTTPS credentials (GitHub, GitLab, Forgejo, Gitea, Bitbucket, `.netrc`, npm, Cargo, PyPI, cloud \
CLIs, and custom APIs) with each item's `item_id`, `kind`, `sentIn`, and bound `places`; \
GET $TILO_EGRESS_URL/v1/dev-auth/gitconfig outputs ready-to-use `git` `insteadOf` rules (save to a \
temp file and pass `GIT_CONFIG_GLOBAL=<file> git fetch/push` so Git Smart HTTP uses Basic auth \
through the broker automatically); call $TILO_EGRESS_URL/v1/proxy/<id>/<host>/<path> for \
authenticated REST/GraphQL/CLI calls; and use $TILO_EGRESS_URL/v1/ssh/identities + /v1/ssh/sign \
for server-side SSH signing.";

/// Metadata for an external coding harness exposed by the host runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodingHarnessInfo {
    pub id: String,
    pub name: String,
}

/// Request sent to [`CodingHost::start_session`] to launch or resume an external coding worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodingStartRequest {
    pub workspace: String,
    pub agent_id: String,
    pub harness: String,
    pub repository: String,
    pub branch: Option<String>,
    pub base: Option<String>,
    pub prompt: String,
    pub instruction: String,
    pub session: Option<String>,
}

/// How an external coding worker ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodingEnding {
    Finished,
    Stopped,
    Failed,
    Lost,
}

impl CodingEnding {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Lost => "lost",
        }
    }
}

/// Final completion summary reported by an external coding worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodingEnded {
    pub how: CodingEnding,
    pub exit: Option<i32>,
    pub words: String,
    pub spent_micros: u64,
}

/// Events streamed back from a running external coding session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodingEvent {
    Session(String),
    Doing(String),
    Says(String),
    Finished { ok: bool, words: String },
    Over(CodingEnded),
}

/// Runtime-supplied implementation that hosts external coding harnesses (e.g. Claude Code, Codex).
pub trait CodingHost: Send + Sync {
    fn harnesses(&self) -> Vec<CodingHarnessInfo>;
    fn is_running(&self, workspace: &str, agent_id: &str) -> bool;
    fn start_session(&self, request: CodingStartRequest) -> Result<String, String>;
    fn stop_session(&self, workspace: &str, agent_id: &str) -> Result<(), String>;
    fn spent_micros(&self, workspace: &str, agent_id: &str) -> Option<u64>;
    fn cleanup_worktree(
        &self,
        workspace: &str,
        repository: &str,
        directory: &str,
    ) -> Result<(), String>;
}

/// JSON-RPC error payload returned when a coding harness invokes Tilo tools outside an active turn.
#[must_use]
pub fn no_turn_rpc_error(request: &Value) -> Option<Value> {
    Some(json!({
        "jsonrpc": "2.0",
        "id": request.get("id")?.clone(),
        "error": { "code": -32000, "message": NO_TURN }
    }))
}

/// Carrier answering egress HTTP proxy & SSH signing approval cards via [`PersonServices`].
pub struct EgressAnswers(Workspaces);

impl EgressAnswers {
    #[must_use]
    pub fn new(workspaces: Workspaces) -> Self {
        Self(workspaces)
    }
}

impl Carries for EgressAnswers {
    fn asked_with(&self, ask: &KeptAsk) -> Option<String> {
        ask.kept
            .get("words")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    fn carry<'a>(&'a self, ask: &'a KeptAsk, answer: Answered) -> Carried<'a> {
        Box::pin(async move {
            if ask.carrier != EGRESS_WAY {
                return Err("That egress approval no longer waits".to_owned());
            }
            if matches!(answer, Answered::No) {
                return Ok(());
            }
            let person: [u8; 32] = hex::decode(&ask.person)
                .ok()
                .and_then(|b| b.try_into().ok())
                .ok_or_else(|| "That egress approval names no person".to_owned())?;
            let digest = ask
                .kept
                .get("digest")
                .and_then(Value::as_str)
                .filter(|d| !d.is_empty())
                .ok_or_else(|| "That egress approval is missing its request digest".to_owned())?;
            let svc = PersonServices::of(&self.0);
            if ask.kept.get("kind").and_then(Value::as_str) == Some("ssh-sign") {
                if matches!(answer, Answered::Always)
                    && let (Some(item_id), Some(place)) = (
                        ask.kept.get("item_id").and_then(Value::as_str),
                        ask.kept.get("place").and_then(Value::as_str),
                    )
                    && let Err(error) = svc
                        .allow_ssh_always(
                            person,
                            &ask.workspace,
                            item_id,
                            place,
                            (&ask.agent, &ask.name),
                        )
                        .await
                {
                    tracing::warn!(%error, "could not persist lasting SSH signing approval");
                }
                svc.allow_ssh_once(person, &ask.workspace, &ask.agent, digest);
            } else {
                svc.allow_gate_once(person, &ask.workspace, &ask.agent, digest);
            }
            Ok(())
        })
    }
}

/// Manager bridging [`CodingHost`] harnesses with per-agent drift tracking and spend accounting.
pub struct Coders {
    host: Arc<dyn CodingHost>,
    drift: Mutex<BTreeMap<(String, String), DriftWatch>>,
    counted_micros: Mutex<BTreeMap<(String, String), u64>>,
}

impl Coders {
    #[must_use]
    pub fn new(host: Arc<dyn CodingHost>) -> Self {
        Self {
            host,
            drift: Mutex::default(),
            counted_micros: Mutex::default(),
        }
    }

    #[must_use]
    pub fn harnesses(&self) -> Vec<(String, String)> {
        self.host
            .harnesses()
            .into_iter()
            .map(|h| (h.id, h.name))
            .collect()
    }

    #[must_use]
    pub fn is_running(&self, workspace: &str, agent_id: &str) -> bool {
        self.host.is_running(workspace, agent_id)
    }

    pub fn start(&self, mut request: CodingStartRequest) -> Result<String, String> {
        request.instruction = if request.instruction.trim().is_empty() {
            DEV_AUTH_EGRESS_INSTRUCTION.to_owned()
        } else {
            format!("{DEV_AUTH_EGRESS_INSTRUCTION}\n\n{}", request.instruction)
        };
        let key = (request.workspace.clone(), request.agent_id.clone());
        self.drift.lock_recover().insert(key, DriftWatch::new());
        self.host.start_session(request)
    }

    pub fn stop(&self, workspace: &str, agent_id: &str) -> Result<(), String> {
        self.host.stop_session(workspace, agent_id)
    }

    /// Return the incremental spend delta (in micros) since the last accounting check.
    #[must_use]
    pub fn take_spend_delta(&self, workspace: &str, agent_id: &str) -> u64 {
        let Some(total) = self.host.spent_micros(workspace, agent_id) else {
            return 0;
        };
        let key = (workspace.to_owned(), agent_id.to_owned());
        let mut map = self.counted_micros.lock_recover();
        let prev = map.get(&key).copied().unwrap_or(0);
        let delta = total.saturating_sub(prev);
        if total > prev {
            map.insert(key, total);
        }
        delta
    }

    /// Observe an external harness activity line for drift/looping.
    pub fn observe_doing(
        &self,
        workspace: &str,
        agent_id: &str,
        what: &str,
    ) -> Option<DriftSignal> {
        let key = (workspace.to_owned(), agent_id.to_owned());
        let synthetic = tilo_model_gateway::host_backend::protocol::ToolCall {
            id: String::new(),
            name: "coding_step".to_owned(),
            input: json!({ "what": what }),
            extra_content: None,
        };
        let ok = tilo_agent_turn::Answer {
            text: String::new(),
            pictures: Vec::new(),
            is_error: false,
        };
        self.drift
            .lock_recover()
            .entry(key)
            .or_default()
            .observe(&synthetic, &ok)
    }

    pub fn cleanup_worktree(
        &self,
        workspace: &str,
        repository: &str,
        directory: &str,
    ) -> Result<(), String> {
        self.host.cleanup_worktree(workspace, repository, directory)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use super::*;

    struct MockCodingHost {
        running: AtomicBool,
        spent: AtomicU64,
    }

    impl CodingHost for MockCodingHost {
        fn harnesses(&self) -> Vec<CodingHarnessInfo> {
            vec![CodingHarnessInfo {
                id: "claude-code".into(),
                name: "Claude Code".into(),
            }]
        }
        fn is_running(&self, _ws: &str, _agent: &str) -> bool {
            self.running.load(Ordering::Relaxed)
        }
        fn start_session(&self, req: CodingStartRequest) -> Result<String, String> {
            if !req.instruction.contains("$TILO_EGRESS_URL") {
                return Err("missing $TILO_EGRESS_URL in instruction".into());
            }
            self.running.store(true, Ordering::Relaxed);
            Ok("sess-1".into())
        }
        fn stop_session(&self, _ws: &str, _agent: &str) -> Result<(), String> {
            self.running.store(false, Ordering::Relaxed);
            Ok(())
        }
        fn spent_micros(&self, _ws: &str, _agent: &str) -> Option<u64> {
            Some(self.spent.load(Ordering::Relaxed))
        }
        fn cleanup_worktree(&self, _ws: &str, _repo: &str, _dir: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn coders_tracks_harnesses_spend_deltas_and_rpc_guard() {
        let host = Arc::new(MockCodingHost {
            running: AtomicBool::new(false),
            spent: AtomicU64::new(0),
        });
        let coders = Coders::new(Arc::clone(&host) as Arc<dyn CodingHost>);
        assert_eq!(
            coders.harnesses(),
            vec![("claude-code".into(), "Claude Code".into())]
        );
        let sess = coders
            .start(CodingStartRequest {
                workspace: "ws-1".into(),
                agent_id: "coder-1".into(),
                harness: "claude-code".into(),
                repository: "app".into(),
                branch: None,
                base: None,
                prompt: "Fix test".into(),
                instruction: "Keep diff small".into(),
                session: None,
            })
            .unwrap();
        assert_eq!(sess, "sess-1");
        assert!(coders.is_running("ws-1", "coder-1"));
        host.spent.store(1_500, Ordering::Relaxed);
        assert_eq!(coders.take_spend_delta("ws-1", "coder-1"), 1_500);
        assert_eq!(coders.take_spend_delta("ws-1", "coder-1"), 0);
        host.spent.store(2_100, Ordering::Relaxed);
        assert_eq!(coders.take_spend_delta("ws-1", "coder-1"), 600);
        coders.stop("ws-1", "coder-1").unwrap();
        assert!(!coders.is_running("ws-1", "coder-1"));

        assert_eq!(
            no_turn_rpc_error(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/list"})),
            Some(json!({"jsonrpc": "2.0", "id": 7, "error": {"code": -32000, "message": NO_TURN}}))
        );
        assert_eq!(
            no_turn_rpc_error(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})),
            None
        );
    }
}
