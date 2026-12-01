//! Unified person confirmation registry, server-side asks, and answer settlement.

pub mod authority;
pub mod connect;

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tilo_actions::remote::Caller;
use tilo_actions::remote::asking::{Asked, AskedBy, Words};
use tilo_lock::MutexRecover as _;
use tilo_person_services::PersonServices;
use tilo_person_services::asking::Allowing;
use tilo_person_services::asking::kept_asks::{KeptAsk, NewAsk};
use tilo_workspace_service::workspaces::Workspaces;

pub const ASKED_FIRST: &str = "asked_person_first";
pub const ACTION_WAY: &str = "action";
pub const WAITING_ALREADY: &str = "Your person is already asked this in your conversation \
     with them and has not answered yet: nothing was done, and nothing is asked a second time. \
     Tell them in one line that it waits for their answer there, and keep out of it until they \
     answer. The rest of what was asked is done without it; do not ask it again in this turn.";
pub const NOT_AS_ASKED: &str =
    "The question no longer says what this server asked, so nothing was done or allowed.";
const COULD_NOT_ASK: &str = "Your person could not be asked this ({why}), so nothing was done, and \
     asking it again does nothing. Say what was not done and why, in one line, and do the rest of \
     what was asked without it.";
const NO_WAY: &str = "Nothing on this server carries that answer out";

/// What a person answered about an ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answered {
    Once,
    Always,
    No,
}

/// Future carrying out a person's answer to a server ask.
pub type Carried<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

/// Carrier for a person's answer to a server-originated [`ServerAsk`].
pub trait Carries: Send + Sync {
    fn carry<'a>(&'a self, ask: &'a KeptAsk, answer: Answered) -> Carried<'a>;
    fn asked_with(&self, _ask: &KeptAsk) -> Option<String> {
        None
    }
}

/// Registry of named answer carriers (e.g. egress, ssh, mail send, vault).
#[derive(Clone, Default)]
pub struct Carriers {
    inner: Arc<Mutex<BTreeMap<String, Arc<dyn Carries>>>>,
}

impl Carriers {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, carrier: impl Into<String>, handler: Arc<dyn Carries>) {
        self.inner.lock_recover().insert(carrier.into(), handler);
    }

    #[must_use]
    pub fn get(&self, carrier: &str) -> Option<Arc<dyn Carries>> {
        self.inner.lock_recover().get(carrier).cloned()
    }

    #[must_use]
    pub fn contains(&self, carrier: &str) -> bool {
        self.inner.lock_recover().contains_key(carrier)
    }

    /// Carry out a claimed [`KeptAsk`] through its registered carrier and persist an "Always"
    /// permission when allowed by [`tilo_person_services::asking::may_grant_lasting`].
    pub async fn carry_out(
        &self,
        workspaces: &Workspaces,
        person: &[u8; 32],
        ask: &KeptAsk,
        answer: Answered,
        asked_by: Option<AskedBy>,
    ) -> Result<Option<String>, String> {
        let services = PersonServices::of(workspaces);
        let not_kept = keep_always_if_allowed(&services, person, ask, answer, asked_by);
        let handler = self.get(&ask.carrier).ok_or_else(|| NO_WAY.to_owned())?;
        handler.carry(ask, answer).await?;
        Ok(not_kept)
    }
}

/// Server-originated question put to a person on behalf of one of their hosted agents.
#[derive(Clone, Debug)]
pub struct ServerAsk {
    pub workspace: String,
    pub person: [u8; 32],
    pub agent: String,
    pub agent_name: String,
    pub conversation: String,
    pub words: String,
    pub carrier: String,
    pub kept: Value,
    pub always: Option<Asked>,
    pub named: Words,
}

/// Asynchronous ask callback handed to subsystems like [`super::coding::Coders`].
#[derive(Clone)]
pub struct Asker {
    ask: Arc<dyn Fn(ServerAsk) -> Carried<'static> + Send + Sync>,
}

impl Asker {
    #[must_use]
    pub fn new(ask: impl Fn(ServerAsk) -> Carried<'static> + Send + Sync + 'static) -> Self {
        Self { ask: Arc::new(ask) }
    }

    pub async fn ask(&self, asking: ServerAsk) -> Result<(), String> {
        (self.ask)(asking).await
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AskedIn {
    pub conversation: String,
    pub cause: String,
    pub session: String,
}

#[must_use]
pub fn asked_in(caller: &Caller) -> Value {
    let turn = caller.turn();
    let kept = AskedIn {
        conversation: turn.map(|t| t.conversation.clone()).unwrap_or_default(),
        cause: turn.map(|t| t.message.clone()).unwrap_or_default(),
        session: caller.agent_session().map(|s| s.id).unwrap_or_default(),
    };
    serde_json::to_value(kept).unwrap_or(Value::Null)
}

#[must_use]
#[allow(
    clippy::literal_string_with_formatting_args,
    reason = "literal template placeholder replaced at runtime"
)]
pub fn could_not_ask(why: &str) -> String {
    COULD_NOT_ASK.replace("{why}", why)
}

#[must_use]
pub fn words_of(words: &Words) -> String {
    let (action, on) = (words.action.trim(), words.on.trim());
    if on.is_empty() {
        format!("I need your answer before I do this: {action}.")
    } else {
        format!("I need your answer before I do this: {action} ({on}).")
    }
}

#[must_use]
pub fn detail_of(ask: &KeptAsk) -> Value {
    let mut detail = Map::from_iter([("ask".into(), json!(ask.ask))]);
    if ask.carrier == ACTION_WAY {
        if let Some(draft) = ask.kept.get("draft") {
            detail.insert("draft".into(), draft.clone());
        }
    } else if let Some(Value::Object(shown)) = ask.kept.get("shown") {
        for (k, v) in shown {
            detail.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    if let Some(scope) = &ask.always {
        let shown_on = serde_json::to_value(&scope.on).ok();
        detail.insert(
            "always".into(),
            json!({
                "agent": {"id": scope.agent, "name": ask.name},
                "workspace": scope.workspace,
                "action": scope.action,
                "on": shown_on,
                "words": ask.words,
            }),
        );
    }
    Value::Object(detail)
}

/// Validate a [`ServerAsk`] and persist it in [`PersonServices::keep_ask`].
/// Returns `Ok(None)` when an equivalent ask is already waiting (`WAITING_ALREADY`).
pub fn record_server_ask(
    services: &PersonServices,
    asking: ServerAsk,
) -> Result<Option<KeptAsk>, String> {
    if asking.carrier.is_empty() || asking.carrier == ACTION_WAY {
        return Err("an ask names the carrier of its answer by a word of its own".to_owned());
    }
    if asking.words.trim().is_empty() {
        return Err("an ask says what is asked".to_owned());
    }
    if asking.always.as_ref().is_some_and(|s| {
        s.workspace != asking.workspace || s.agent != asking.agent || !s.is_named()
    }) {
        return Err("what always covers is that agent's, in that workspace".to_owned());
    }
    let new = NewAsk {
        workspace: asking.workspace,
        agent: asking.agent,
        name: asking.agent_name,
        carrier: asking.carrier,
        kept: asking.kept,
        always: asking.always,
        words: asking.named,
        asked_in: serde_json::to_value(AskedIn {
            conversation: asking.conversation,
            cause: String::new(),
            session: String::new(),
        })
        .map_err(|e| e.to_string())?,
    };
    services.keep_ask(&asking.person, new)
}

/// Persist a lasting permission when `answer == Answered::Always` and the ask carries a valid scope.
/// Returns `Some(note)` if saving the lasting grant failed (so the caller can tell the person).
#[must_use]
pub fn keep_always_if_allowed(
    services: &PersonServices,
    person: &[u8; 32],
    claimed: &KeptAsk,
    answer: Answered,
    asked_by: Option<AskedBy>,
) -> Option<String> {
    if answer != Answered::Always {
        return None;
    }
    let scope = claimed.always.clone()?;
    if !tilo_person_services::asking::may_grant_lasting(&scope) {
        return Some(
            "This ran once. That action asks every time and cannot be saved as always allowed."
                .to_owned(),
        );
    }
    let allowing = Allowing {
        scope,
        name: claimed.name.clone(),
        words: claimed.words.clone(),
        asked_by,
    };
    services.let_always(person, allowing).err().map(|e| {
        format!(
            "This ran once. It could not be kept as always allowed ({e}), so it asks again next time."
        )
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct TestAskWay {
        calls: Arc<AtomicUsize>,
    }

    impl Carries for TestAskWay {
        fn carry<'a>(&'a self, _ask: &'a KeptAsk, _answer: Answered) -> Carried<'a> {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::Relaxed);
                Ok(())
            })
        }
    }

    #[test]
    fn ask_ways_words_and_detail_rendering() {
        let registry = Carriers::new();
        let calls = Arc::new(AtomicUsize::new(0));
        registry.register(
            "test.carrier",
            Arc::new(TestAskWay {
                calls: Arc::clone(&calls),
            }),
        );
        assert!(registry.contains("test.carrier"));
        assert!(!registry.contains("other"));

        assert_eq!(
            words_of(&Words {
                action: "Send mail".into(),
                on: "work@example.com".into(),
                place: String::new(),
            }),
            "I need your answer before I do this: Send mail (work@example.com)."
        );
        assert_eq!(
            words_of(&Words {
                action: "Run deploy".into(),
                on: String::new(),
                place: String::new(),
            }),
            "I need your answer before I do this: Run deploy."
        );
        let ask = KeptAsk {
            ask: "0123456789abcdef0123456789abcdef".into(),
            workspace: "ws-1".into(),
            person: "aa".repeat(32),
            agent: "scout".into(),
            name: "Scout".into(),
            carrier: "test.carrier".into(),
            kept: json!({"shown": {"origin": "https://api.example.com"}}),
            always: None,
            words: Words::default(),
            asked_in: Value::Null,
            started: false,
            interrupted: false,
            asked_at_ms: 1,
        };
        let detail = detail_of(&ask);
        assert_eq!(detail["ask"], json!("0123456789abcdef0123456789abcdef"));
        assert_eq!(detail["origin"], json!("https://api.example.com"));
    }
}
