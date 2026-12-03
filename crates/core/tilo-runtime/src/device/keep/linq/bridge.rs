//! Bidirectional Tilo Personal Assistant <-> Linq iMessage bridge.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hyper::{HeaderMap, StatusCode};
use ring::rand::{SecureRandom as _, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tilo_actions::contract::ActionKind;
use tilo_actions::params::{ActionParam, ParamType};
use tilo_actions::remote::person_imessage::{
    self, BeginLink, ClaimPreview, ClaimToken, IMessageStatus, MAX_CLAIM_TOKEN_BYTES, PendingLink,
};
use tilo_actions::remote::{
    ActionCallError, Caller, CatalogueProvider, CatalogueQuery, CatalogueRow, InvokeArgument,
    InvokeRequest, ReceiptStatus, RemoteActionTarget,
};
use tilo_actions::{ActionAddress, InvocationId, MemberId};
use tilo_app_host::agents::assistant::assistant_of;
use tilo_app_host::agents::telling::{Outside, words_outside};
use tilo_lock::MutexRecover as _;
use tilo_person_services::PersonServices;
use tilo_person_services::imessage_port::IMessagePort;
use tilo_person_services::person_telling::{Offered, OfferedTarget, Told};
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::workspaces::Workspaces;
use tilo_workspace_service::workspaces::actions::{Publisher, Verb};
use tilo_workspace_service::workspaces::providers::{
    Answered, Answering, WorkspaceAnswers, WorkspaceCall,
};
use tilo_workspace_service::workspaces::requests::{
    answer as action_answer, argument as action_argument, asking_person,
};

use super::client::{
    ERR_UNSUPPORTED_MESSAGE_TYPE, ExperienceAction, IMessageAppLayout, LinqClient, LinqError,
    MessageContent, MessagePart, ReplyTo, SentMessageInfo,
};
use super::markdown::markdown_to_bubbles;
use super::webhook::{
    InboundEvent, InboundMessage, InboundMessageFailure, InboundPhoneStatus, InboundPollVote,
    InboundReaction, Verifier, is_opt_out_keyword, parse_event,
};
use super::{ArtifactTarget, LinqSetup, encode_query, read_secret_file};

const CHAT: &str = tilo_app_id::apps::CHAT;
const CHAT_CONVERSATIONS_RESOURCE: &str = "tl:so.tilo.chat:root-lmdoxbnn";
const CHAT_WRITE_TO_ACTION: &str = "write_to";
const DEFAULT_SITE_ORIGIN: &str = "https://tilo.sh";
const PACKAGE_PRIMARY_RECORD: &str = "@tilo:package-primary";
const MAX_TRACKED_MESSAGES: usize = 512;
const MAX_TRACKED_CARDS: usize = 256;
const MAX_TRACKED_POLLS: usize = 128;
const MAX_PENDING_LINKS: usize = 512;
const MAX_PENDING_CLAIMS: usize = 512;
const LINK_TTL_MS: i64 = 10 * 60 * 1_000;
const CLAIM_TTL_MS: i64 = 15 * 60 * 1_000;
const UNBOUND_REPLY_COOLDOWN_MS: i64 = 15 * 60 * 1_000;
const LINK_MISS_WINDOW_MS: i64 = 10 * 60 * 1_000;
const MAX_LINK_MISSES_PER_SENDER: u32 = 5;
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const LINK_CODE_LEN: usize = 8;
const CONNECTED_WELCOME: &str = "All set! Your iMessage is now connected to your Tilo Assistant. Save this contact if you\u{2019}d like \u{2014} you can text me anything right here.";
const EXPIRED_CLAIM_ERR: &str =
    "this iMessage link expired — send another text to get a fresh link";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonBinding {
    pub person_hex: String,
    pub workspace: String,
    pub phone_number: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(default)]
    pub opted_out: bool,
}

/// A live Tilo artifact attached to an outbound assistant message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboundArtifact {
    pub target: ArtifactTarget,
    pub title: String,
    pub subtitle: String,
}

/// One answer choice offered on an outbound assistant question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboundQuestionOption {
    pub id: String,
    pub label: String,
    pub target: Option<OfferedTarget>,
    pub arguments: Map<String, Value>,
}

/// Interactive question state attached to an outbound assistant message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutboundQuestion {
    pub is_secret: bool,
    pub waiting: bool,
    pub options: Vec<OutboundQuestionOption>,
}

/// Outbound assistant message handed to [`LinqBridge::deliver_assistant_message`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutboundMessage {
    pub id: String,
    pub conversation: String,
    pub text: String,
    pub parent: Option<String>,
    pub artifact: Option<OutboundArtifact>,
    pub question: Option<OutboundQuestion>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ArtifactCardRecord {
    linq_message_id: String,
    chat_id: String,
    url: String,
    title: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredAction {
    app: String,
    #[serde(default)]
    record: String,
    resource: String,
    action: String,
    #[serde(default)]
    arguments: Map<String, Value>,
}

impl StoredAction {
    fn from_offered(offered: &Offered) -> Self {
        Self {
            app: offered.target.app.clone(),
            record: offered.target.record.clone(),
            resource: offered.target.resource.clone(),
            action: offered.target.action.clone(),
            arguments: offered.arguments.clone(),
        }
    }

    fn from_option(opt: &OutboundQuestionOption) -> Option<Self> {
        let target = opt.target.as_ref()?;
        Some(Self {
            app: target.app.clone(),
            record: target.record.clone(),
            resource: target.resource.clone(),
            action: target.action.clone(),
            arguments: opt.arguments.clone(),
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PollRecord {
    workspace: String,
    person_hex: String,
    tilo_message_id: String,
    option_to_action: BTreeMap<String, StoredAction>,
    text_to_action: BTreeMap<String, StoredAction>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PendingQuestionTapback {
    workspace: String,
    person_hex: String,
    tilo_message_id: String,
    action: StoredAction,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PendingLinkRecord {
    person_hex: String,
    workspace: String,
    normalized_code: String,
    display_code: String,
    expires_at_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PendingClaimRecord {
    token: String,
    phone_number: String,
    chat_id: String,
    expires_at_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedState {
    bindings: Vec<PersonBinding>,
    forwarded_tilo_messages: Vec<String>,
    linq_to_tilo: HashMap<String, String>,
    tilo_to_linq: HashMap<String, String>,
    artifact_cards: HashMap<String, ArtifactCardRecord>,
    card_fallbacks: HashMap<String, (String, String)>,
    polls: HashMap<String, PollRecord>,
    question_tapbacks: HashMap<String, PendingQuestionTapback>,
    line_states: HashMap<String, String>,
    #[serde(default)]
    pending_links: Vec<PendingLinkRecord>,
    #[serde(default)]
    pending_claims: Vec<PendingClaimRecord>,
}

fn push_bounded<T>(vec: &mut Vec<T>, item: T, max: usize) {
    if vec.len() >= max {
        let excess = vec.len().saturating_sub(max.saturating_sub(1));
        vec.drain(..excess);
    }
    vec.push(item);
}

fn insert_bounded<V>(map: &mut HashMap<String, V>, key: String, val: V, max: usize) {
    if map.len() >= max
        && !map.contains_key(&key)
        && let Some(first) = map.keys().next().cloned()
    {
        map.remove(&first);
    }
    map.insert(key, val);
}

impl PersistedState {
    fn load(path: &Path) -> Self {
        if !path.exists() {
            return Self::default();
        }
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "failed to read linq bridge state");
                return Self::default();
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(state) => state,
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "failed to decode linq bridge state");
                Self::default()
            }
        }
    }

    fn save(&self, path: &Path) {
        if let Some(parent) = path.parent()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            tracing::warn!(%error, path = %parent.display(), "failed to create linq state dir");
            return;
        }
        let bytes = match serde_json::to_vec_pretty(self) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "failed to encode linq bridge state");
                return;
            }
        };
        let tmp = path.with_extension("json.tmp");
        if let Err(error) = std::fs::write(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, path))
        {
            tracing::warn!(%error, path = %path.display(), "failed to persist linq bridge state");
        }
    }

    fn binding_for_person(&self, person_hex: &str) -> Option<&PersonBinding> {
        self.bindings.iter().find(|b| b.person_hex == person_hex)
    }

    fn binding_for_person_mut(&mut self, person_hex: &str) -> Option<&mut PersonBinding> {
        self.bindings
            .iter_mut()
            .find(|b| b.person_hex == person_hex)
    }

    fn binding_for_inbound_mut(
        &mut self,
        sender: &str,
        chat_id: &str,
    ) -> Option<&mut PersonBinding> {
        self.bindings.iter_mut().find(|b| {
            (!sender.is_empty() && b.phone_number == sender)
                || (!chat_id.is_empty() && b.chat_id.as_deref() == Some(chat_id))
        })
    }

    fn note_forwarded(&mut self, key: String) {
        if !self.forwarded_tilo_messages.contains(&key) {
            push_bounded(&mut self.forwarded_tilo_messages, key, MAX_TRACKED_MESSAGES);
        }
    }

    fn note_pair(&mut self, tilo_id: String, linq_id: String) {
        if linq_id.is_empty() || tilo_id.is_empty() {
            return;
        }
        if self.linq_to_tilo.len() >= MAX_TRACKED_MESSAGES {
            self.linq_to_tilo.clear();
            self.tilo_to_linq.clear();
        }
        self.linq_to_tilo.insert(linq_id.clone(), tilo_id.clone());
        self.tilo_to_linq.insert(tilo_id, linq_id);
    }

    fn note_card(&mut self, key: String, record: ArtifactCardRecord) {
        insert_bounded(
            &mut self.card_fallbacks,
            record.linq_message_id.clone(),
            (record.chat_id.clone(), record.url.clone()),
            MAX_TRACKED_CARDS,
        );
        insert_bounded(&mut self.artifact_cards, key, record, MAX_TRACKED_CARDS);
    }

    fn is_line_delivery_limited(&self, from: Option<&str>) -> bool {
        let is_lim = |s: &String| s.eq_ignore_ascii_case("DELIVERY_LIMITED");
        if let Some(line) = from {
            return self.line_states.get(line).is_some_and(is_lim);
        }
        !self.line_states.is_empty() && self.line_states.values().all(is_lim)
    }

    fn prune_link_state(&mut self, now_ms: i64) -> bool {
        let before = (self.pending_links.len(), self.pending_claims.len());
        self.pending_links.retain(|e| e.expires_at_ms > now_ms);
        self.pending_claims.retain(|e| e.expires_at_ms > now_ms);
        before != (self.pending_links.len(), self.pending_claims.len())
    }

    /// Atomically bind `person_hex` + `workspace` to `phone_number`, detaching any previous owner.
    fn upsert_binding(
        &mut self,
        person_hex: String,
        workspace: String,
        phone_number: String,
        chat_id: Option<String>,
    ) {
        self.bindings
            .retain(|b| b.person_hex != person_hex && b.phone_number != phone_number);
        self.pending_links.retain(|p| p.person_hex != person_hex);
        self.pending_claims
            .retain(|c| c.phone_number != phone_number);
        self.bindings.push(PersonBinding {
            person_hex,
            workspace,
            phone_number,
            chat_id,
            opted_out: false,
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookOutcome {
    pub status: StatusCode,
    pub message: &'static str,
}

#[derive(Clone)]
pub struct LinqBridge {
    inner: Arc<Inner>,
}

struct Inner {
    client: LinqClient,
    verifier: Option<Verifier>,
    workspaces: Workspaces,
    from_number: Option<String>,
    resolved_from: Mutex<Option<String>>,
    site_origin: String,
    state_path: PathBuf,
    state: Mutex<PersistedState>,
    typing_chats: Mutex<HashSet<String>>,
    unbound_replies: Mutex<HashMap<String, i64>>,
    link_misses: Mutex<HashMap<String, (i64, u32)>>,
}

struct BridgeParts {
    client: LinqClient,
    verifier: Option<Verifier>,
    workspaces: Workspaces,
    state_path: PathBuf,
    site_origin: String,
    from_number: Option<String>,
    persisted: PersistedState,
}

impl LinqBridge {
    #[must_use]
    pub fn open(
        setup: Option<&LinqSetup>,
        state_root: &Path,
        workspaces: Workspaces,
        fallback_site: Option<&str>,
    ) -> Option<Self> {
        let setup = setup?;
        let token_raw = match read_secret_file(&setup.api_key_file) {
            Ok(token) => token,
            Err(error) => {
                tracing::warn!(%error, "linq bridge disabled: API key unreadable");
                return None;
            }
        };
        let verifier = match &setup.webhook_secret_file {
            Some(path) => {
                let raw = match read_secret_file(path) {
                    Ok(raw) => raw,
                    Err(error) => {
                        tracing::warn!(%error, "linq bridge disabled: webhook secret unreadable");
                        return None;
                    }
                };
                match Verifier::new(&raw) {
                    Ok(v) => Some(v),
                    Err(error) => {
                        tracing::warn!(%error, "linq bridge disabled: webhook secret invalid");
                        return None;
                    }
                }
            }
            None => None,
        };
        let client = match LinqClient::new(
            super::BearerToken::new(token_raw),
            setup.api_base.as_deref(),
        ) {
            Ok(client) => client,
            Err(error) => {
                tracing::warn!(%error, "linq bridge disabled: invalid API client setup");
                return None;
            }
        };
        let site_origin = setup
            .site_origin
            .as_deref()
            .or(fallback_site)
            .unwrap_or(DEFAULT_SITE_ORIGIN)
            .trim_end_matches('/')
            .to_owned();
        let state_path = state_root.join("linq").join("state.json");
        let mut persisted = PersistedState::load(&state_path);
        for binding in &setup.bindings {
            let person_hex = hex::encode(binding.person);
            if let Some(existing) = persisted.binding_for_person_mut(&person_hex) {
                existing.workspace.clone_from(&binding.workspace);
                existing.phone_number.clone_from(&binding.phone_number);
            } else {
                persisted.bindings.push(PersonBinding {
                    person_hex,
                    workspace: binding.workspace.clone(),
                    phone_number: binding.phone_number.clone(),
                    chat_id: None,
                    opted_out: false,
                });
            }
        }
        persisted.save(&state_path);
        Some(Self::from_parts(BridgeParts {
            client,
            verifier,
            workspaces,
            state_path,
            site_origin,
            from_number: setup.from_number.clone(),
            persisted,
        }))
    }

    fn from_parts(parts: BridgeParts) -> Self {
        Self {
            inner: Arc::new(Inner {
                client: parts.client,
                verifier: parts.verifier,
                workspaces: parts.workspaces,
                resolved_from: Mutex::new(parts.from_number.clone()),
                from_number: parts.from_number,
                site_origin: parts.site_origin,
                state_path: parts.state_path,
                state: Mutex::new(parts.persisted),
                typing_chats: Mutex::default(),
                unbound_replies: Mutex::default(),
                link_misses: Mutex::default(),
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        client: LinqClient,
        verifier: Option<Verifier>,
        workspaces: Workspaces,
        state_path: PathBuf,
        site_origin: String,
        from_number: Option<String>,
    ) -> Self {
        let persisted = PersistedState::load(&state_path);
        Self::from_parts(BridgeParts {
            client,
            verifier,
            workspaces,
            state_path,
            site_origin,
            from_number,
            persisted,
        })
    }

    /// Register this bridge on the workspace service's provider registry under
    /// [`person_imessage::PROVIDER`] (`so.tilo.assistant / assistant.imessage`).
    pub fn register_provider(&self) {
        self.inner.workspaces.providers().answer_in_workspaces(
            person_imessage::PROVIDER,
            person_imessage::PROVIDER,
            Arc::new(self.clone()),
        );
        PersonServices::of(&self.inner.workspaces).set_imessage(Arc::new(self.clone()));
    }

    fn mutate_state<R>(&self, f: impl FnOnce(&mut PersistedState) -> (R, bool)) -> R {
        let mut state = self.inner.state.lock_recover();
        let (res, dirty) = f(&mut state);
        if dirty {
            state.save(&self.inner.state_path);
        }
        res
    }

    pub fn bind_person(&self, binding: PersonBinding) {
        self.mutate_state(|s| {
            if let Some(e) = s.binding_for_person_mut(&binding.person_hex) {
                *e = binding;
            } else {
                s.bindings.push(binding);
            }
            ((), true)
        });
    }

    #[must_use]
    pub fn bindings(&self) -> Vec<PersonBinding> {
        self.inner.state.lock_recover().bindings.clone()
    }

    #[must_use]
    pub fn client(&self) -> &LinqClient {
        &self.inner.client
    }

    /// Verify and process an inbound webhook POST body (fail-closed without signing secret).
    pub async fn handle_webhook(&self, headers: &HeaderMap, raw_body: &[u8]) -> WebhookOutcome {
        let Some(verifier) = &self.inner.verifier else {
            return WebhookOutcome {
                status: StatusCode::SERVICE_UNAVAILABLE,
                message: "linq webhook signing secret not configured",
            };
        };
        let now_secs = tilo_clock::unix_now_ms_i64()
            .checked_div(1_000)
            .unwrap_or(0);
        let checked = match verifier.verify(headers, raw_body, now_secs) {
            Ok(v) => v,
            Err(error) => {
                tracing::warn!(%error, "rejected linq webhook delivery");
                return WebhookOutcome {
                    status: StatusCode::UNAUTHORIZED,
                    message: "invalid webhook signature",
                };
            }
        };
        if checked.duplicate {
            return WebhookOutcome {
                status: StatusCode::OK,
                message: "duplicate ignored",
            };
        }
        let (_, event) = match parse_event(raw_body) {
            Ok(parsed) => parsed,
            Err(error) => {
                tracing::warn!(%error, "malformed linq webhook payload");
                return WebhookOutcome {
                    status: StatusCode::BAD_REQUEST,
                    message: "malformed webhook payload",
                };
            }
        };
        self.dispatch_inbound(event).await;
        WebhookOutcome {
            status: StatusCode::OK,
            message: "ok",
        }
    }

    pub async fn dispatch_inbound(&self, event: InboundEvent) {
        match event {
            InboundEvent::MessageReceived(msg) => self.on_message_received(msg).await,
            InboundEvent::PollVoteAdded(vote) => self.on_poll_vote(vote).await,
            InboundEvent::ReactionAdded(r) => self.on_reaction_added(r).await,
            InboundEvent::MessageFailed(f) => self.on_message_failed(f).await,
            InboundEvent::PhoneStatusUpdated(st) => self.on_phone_status(st),
            InboundEvent::Other(_) => {}
        }
    }

    async fn on_message_received(&self, msg: InboundMessage) {
        if msg.is_from_me {
            return;
        }
        let now_ms = tilo_clock::unix_now_ms_i64();
        if is_opt_out_keyword(&msg.text) {
            self.mutate_state(|s| {
                if let Some(b) = s.binding_for_inbound_mut(&msg.sender_handle, &msg.chat_id) {
                    b.opted_out = true;
                    return ((), true);
                }
                ((), false)
            });
            return;
        }
        if let Some(code) = extract_link_code(&msg.text)
            && !msg.sender_handle.is_empty()
            && self.try_complete_link(&msg, &code, now_ms).await
        {
            return;
        }
        let binding = self.mutate_state(|s| {
            let Some(entry) = s.binding_for_inbound_mut(&msg.sender_handle, &msg.chat_id) else {
                return (None, false);
            };
            entry.opted_out = false;
            if !msg.chat_id.is_empty() {
                entry.chat_id = Some(msg.chat_id.clone());
            }
            (Some(entry.clone()), true)
        });
        let Some(binding) = binding else {
            self.reply_unbound_claim(&msg, now_ms).await;
            return;
        };
        if !msg.chat_id.is_empty() {
            let _ = tilo_failure::ignored!(
                "best-effort iMessage read receipt does not block inbound message handling",
                self.inner.client.mark_read(&msg.chat_id).await
            );
            match self.inner.client.set_typing(&msg.chat_id, true).await {
                Ok(()) => {
                    self.inner
                        .typing_chats
                        .lock_recover()
                        .insert(msg.chat_id.clone());
                }
                Err(error) => {
                    tracing::warn!(%error, chat_id = %msg.chat_id, "failed to start linq typing indicator");
                }
            }
        }
        let mut text = msg.text.trim().to_owned();
        for url in &msg.media_urls {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str("[Attachment: ");
            text.push_str(url);
            text.push(']');
        }
        if text.is_empty() {
            return;
        }
        let parent = msg.reply_to_message_id.as_deref().and_then(|id| {
            self.inner
                .state
                .lock_recover()
                .linq_to_tilo
                .get(id)
                .cloned()
        });
        match self
            .post_person_message(&binding, &text, parent.as_deref())
            .await
        {
            Ok(tilo_id) => self.mutate_state(|s| {
                s.note_pair(tilo_id.clone(), msg.message_id);
                s.note_forwarded(format!("{}:{tilo_id}", binding.workspace));
                ((), true)
            }),
            Err(error) => {
                tracing::warn!(workspace = %binding.workspace, %error, "failed to post inbound linq message");
                if !msg.chat_id.is_empty() {
                    let _ = tilo_failure::ignored!(
                        "best-effort clearing of typing indicator after post failure",
                        self.inner.client.set_typing(&msg.chat_id, false).await
                    );
                    self.inner.typing_chats.lock_recover().remove(&msg.chat_id);
                }
            }
        }
    }

    async fn on_poll_vote(&self, vote: InboundPollVote) {
        if vote.is_from_me {
            return;
        }
        let target = {
            let s = self.inner.state.lock_recover();
            s.polls.get(&vote.message_id).and_then(|p| {
                let act = p
                    .option_to_action
                    .get(&vote.option_id)
                    .or_else(|| p.text_to_action.get(&vote.option_text))?;
                let b = s.binding_for_person(&p.person_hex)?;
                Some((b.clone(), p.tilo_message_id.clone(), act.clone()))
            })
        };
        if let Some((binding, msg_id, action)) = target
            && let Err(error) = self.invoke_stored_action(&binding, &action).await
        {
            tracing::warn!(workspace = %binding.workspace, question = %msg_id, %error, "failed to apply poll vote");
        }
    }

    async fn on_reaction_added(&self, reaction: InboundReaction) {
        let positive = !reaction.is_from_me
            && (matches!(reaction.reaction_type.as_str(), "like" | "love")
                || reaction.custom_emoji.as_deref() == Some("👍"));
        if !positive {
            return;
        }
        let target = {
            let s = self.inner.state.lock_recover();
            s.question_tapbacks.get(&reaction.message_id).and_then(|p| {
                let b = s.binding_for_person(&p.person_hex)?;
                Some((b.clone(), p.tilo_message_id.clone(), p.action.clone()))
            })
        };
        if let Some((binding, msg_id, action)) = target
            && let Err(error) = self.invoke_stored_action(&binding, &action).await
        {
            tracing::warn!(workspace = %binding.workspace, question = %msg_id, %error, "failed to apply tapback");
        }
    }

    async fn on_message_failed(&self, failure: InboundMessageFailure) {
        if failure.error_code != Some(ERR_UNSUPPORTED_MESSAGE_TYPE) {
            return;
        }
        let fallback = self.mutate_state(|s| {
            let e = s.card_fallbacks.remove(&failure.message_id);
            let dirty = e.is_some();
            (e, dirty)
        });
        let Some((chat_id, url)) = fallback else {
            return;
        };
        let target_chat = if failure.chat_id.is_empty() {
            chat_id
        } else {
            failure.chat_id
        };
        if !target_chat.is_empty()
            && let Err(error) = self
                .inner
                .client
                .send_to_chat(
                    &target_chat,
                    MessageContent::parts(vec![MessagePart::Link { value: url }]),
                    false,
                )
                .await
        {
            tracing::warn!(%error, chat_id = %target_chat, "failed to send 4005 fallback link");
        }
    }

    fn on_phone_status(&self, status: InboundPhoneStatus) {
        if !status.phone_number.is_empty() && !status.new_state.is_empty() {
            self.mutate_state(|s| {
                s.line_states.insert(status.phone_number, status.new_state);
                ((), true)
            });
        }
    }

    pub async fn run(self) {
        let mut writes = self.inner.workspaces.document_writes();
        loop {
            match writes.recv().await {
                Ok(w) if w.app == CHAT => {
                    self.scan_chat_record(&w.workspace, &w.record).await;
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "linq bridge lagged on workspace document writes");
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    }

    /// Inspect a newly written Chat record (`so.tilo.chat`) and forward any completed
    /// assistant direct messages to bound people via Linq.
    #[allow(
        clippy::too_many_lines,
        reason = "scans Chat record messages and forwards completed replies to bound Linq peers"
    )]
    pub async fn scan_chat_record(&self, workspace: &str, record: &str) {
        let bindings: Vec<PersonBinding> = self
            .inner
            .state
            .lock_recover()
            .bindings
            .iter()
            .filter(|b| b.workspace == workspace && !b.opted_out)
            .cloned()
            .collect();
        if bindings.is_empty() {
            return;
        }
        let fields = match self
            .inner
            .workspaces
            .resource_fields(workspace, CHAT, record)
            .await
        {
            Ok(Some(fields)) => fields,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%workspace, %record, %error, "linq failed to read chat record fields");
                return;
            }
        };
        let Some(text) = fields
            .get("body")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        // Only forward assistant-authored turn replies (non-empty `turn` marker on tilolang Chat Message).
        let is_assistant_turn = fields
            .get("turn")
            .and_then(Value::as_str)
            .is_some_and(|t| !t.trim().is_empty());
        if !is_assistant_turn {
            return;
        }
        let parent = fields
            .get("reply_to")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let conversation = fields
            .get("$in")
            .and_then(|v| v.get("id"))
            .and_then(Value::as_str)
            .unwrap_or(record)
            .to_owned();
        let participants: Option<Vec<String>> = fields
            .get("$in")
            .and_then(|v| v.get("people"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(Value::to_string).collect());

        for binding in bindings {
            let person = match decode_person(&binding.person_hex) {
                Ok(person) => person,
                Err(error) => {
                    tracing::warn!(%error, "skipping linq binding with invalid person key");
                    continue;
                }
            };
            let assistant = match assistant_of(&self.inner.workspaces, workspace, &person).await {
                Ok(Some(asst)) => asst,
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!(%workspace, %error, "linq failed to look up person assistant");
                    continue;
                }
            };
            if let Some(people) = &participants {
                let has_person = people.iter().any(|p| p.contains(&binding.person_hex));
                let has_asst = people.iter().any(|p| p.contains(&assistant.id.0));
                if !has_person || !has_asst || people.len() > 2 {
                    continue;
                }
            }
            let key = format!("{workspace}:{record}");
            if self
                .inner
                .state
                .lock_recover()
                .forwarded_tilo_messages
                .contains(&key)
            {
                continue;
            }
            let outbound = OutboundMessage {
                id: record.to_owned(),
                conversation: conversation.clone(),
                text: text.to_owned(),
                parent: parent.clone(),
                artifact: extract_chat_artifact(workspace, &conversation, record, &fields),
                question: None,
            };
            self.deliver_assistant_message(&binding, workspace, &outbound)
                .await;
            self.mutate_state(|s| {
                s.note_forwarded(key);
                ((), true)
            });
        }
    }

    pub async fn deliver_assistant_message(
        &self,
        binding: &PersonBinding,
        workspace: &str,
        msg: &OutboundMessage,
    ) {
        if binding.opted_out
            || self
                .inner
                .state
                .lock_recover()
                .is_line_delivery_limited(self.inner.from_number.as_deref())
        {
            return;
        }
        if let Some(chat_id) = &binding.chat_id
            && self.inner.typing_chats.lock_recover().remove(chat_id)
        {
            let _ = tilo_failure::ignored!(
                "best-effort clearing of typing indicator before assistant reply",
                self.inner.client.set_typing(chat_id, false).await
            );
        }
        let reply_to = msg
            .parent
            .as_deref()
            .and_then(|p| self.inner.state.lock_recover().tilo_to_linq.get(p).cloned());
        if let Some(q) = &msg.question
            && q.is_secret
        {
            let target = ArtifactTarget::Item {
                workspace: workspace.to_owned(),
                item: msg.id.clone(),
            };
            let url = target.universal_url(&self.inner.site_origin);
            let prompt = if msg.text.trim().is_empty() {
                "I need a secret saved securely in your Tilo vault to continue."
            } else {
                msg.text.trim()
            };
            let _ = self
                .send_markdown_text(binding, prompt, reply_to.as_deref(), false, Some(&url))
                .await;
            self.send_or_update_artifact_card(
                binding,
                &target,
                "Enter secret in Tilo",
                "Protected vault field · never sent in chat",
                "Open Tilo",
                false,
            )
            .await;
            return;
        }
        let artifact_url = msg
            .artifact
            .as_ref()
            .map(|a| a.target.universal_url(&self.inner.site_origin));
        let mut last_id = None;
        if !msg.text.trim().is_empty()
            && let Some(sent_id) = self
                .send_markdown_text(
                    binding,
                    &msg.text,
                    reply_to.as_deref(),
                    false,
                    artifact_url.as_deref(),
                )
                .await
        {
            self.mutate_state(|s| {
                s.note_pair(msg.id.clone(), sent_id.clone());
                ((), true)
            });
            last_id = Some(sent_id);
        }
        if let Some(artifact) = &msg.artifact {
            self.send_or_update_artifact_card(
                binding,
                &artifact.target,
                &artifact.title,
                &artifact.subtitle,
                "Open live",
                false,
            )
            .await;
        }
        if let Some(q) = &msg.question
            && q.waiting
            && !q.options.is_empty()
        {
            let choices: Vec<(String, StoredAction)> = q
                .options
                .iter()
                .filter_map(|opt| Some((opt.label.clone(), StoredAction::from_option(opt)?)))
                .collect();
            self.deliver_action_controls(binding, workspace, &msg.id, last_id.as_deref(), &choices)
                .await;
        }
    }

    async fn deliver_action_controls(
        &self,
        binding: &PersonBinding,
        workspace: &str,
        msg_id: &str,
        last_linq_id: Option<&str>,
        choices: &[(String, StoredAction)],
    ) {
        if let (Some(lid), Some((_, first_action))) = (last_linq_id, choices.first()) {
            self.mutate_state(|s| {
                s.question_tapbacks.insert(
                    lid.to_owned(),
                    PendingQuestionTapback {
                        workspace: workspace.to_owned(),
                        person_hex: binding.person_hex.clone(),
                        tilo_message_id: msg_id.to_owned(),
                        action: first_action.clone(),
                    },
                );
                ((), true)
            });
        }
        if choices.len() < 2 {
            return;
        }
        let chat_id = self
            .inner
            .state
            .lock_recover()
            .binding_for_person(&binding.person_hex)
            .and_then(|b| b.chat_id.clone());
        let Some(chat_id) = chat_id else {
            return;
        };
        let labels: Vec<String> = choices.iter().map(|(label, _)| label.clone()).collect();
        let idem = format!("tilo-q-{workspace}-{msg_id}");
        match self
            .inner
            .client
            .send_poll(&chat_id, &labels, Some(&idem))
            .await
        {
            Ok(created) if !created.message_id.is_empty() => {
                let (mut opt_map, mut text_map) = (BTreeMap::new(), BTreeMap::new());
                for (idx, (label, action)) in choices.iter().enumerate() {
                    text_map.insert(label.clone(), action.clone());
                    if let Some(opt) = created.options.get(idx) {
                        opt_map.insert(opt.id.clone(), action.clone());
                    }
                }
                self.mutate_state(|s| {
                    insert_bounded(
                        &mut s.polls,
                        created.message_id,
                        PollRecord {
                            workspace: workspace.to_owned(),
                            person_hex: binding.person_hex.clone(),
                            tilo_message_id: msg_id.to_owned(),
                            option_to_action: opt_map,
                            text_to_action: text_map,
                        },
                        MAX_TRACKED_POLLS,
                    );
                    ((), true)
                });
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, workspace, question = msg_id, "failed to send linq question poll");
            }
        }
    }

    async fn send_markdown_text(
        &self,
        binding: &PersonBinding,
        markdown: &str,
        reply_to: Option<&str>,
        force_notify: bool,
        elide_url: Option<&str>,
    ) -> Option<String> {
        let mut last_id = None;
        for (idx, bubble) in markdown_to_bubbles(markdown, elide_url)
            .into_iter()
            .enumerate()
        {
            let mut content = MessageContent::parts(vec![MessagePart::Text {
                value: bubble.text,
                text_decorations: bubble.decorations,
            }]);
            if idx == 0
                && let Some(parent_id) = reply_to
            {
                content.reply_to = Some(ReplyTo {
                    message_id: parent_id.to_owned(),
                    part_index: Some(0),
                });
            }
            match self.send_content(binding, content, force_notify).await {
                Ok(sent) if !sent.message_id.is_empty() => last_id = Some(sent.message_id),
                Ok(_) => {}
                Err(error) => {
                    self.handle_send_error(&binding.person_hex, &error);
                    break;
                }
            }
        }
        last_id
    }

    pub async fn send_or_update_artifact_card(
        &self,
        binding: &PersonBinding,
        target: &ArtifactTarget,
        title: &str,
        subtitle: &str,
        button: &str,
        force_notify: bool,
    ) {
        let url = target.universal_url(&self.inner.site_origin);
        let experience = ExperienceAction::open_link(title, Some(subtitle), Some(button), &url);
        let existing = {
            let s = self.inner.state.lock_recover();
            let cid = s
                .binding_for_person(&binding.person_hex)
                .and_then(|b| b.chat_id.as_deref())
                .unwrap_or("");
            s.artifact_cards
                .get(&format!("{cid}|{}", target.key()))
                .cloned()
        };
        if let Some(card) = existing {
            let layout = IMessageAppLayout {
                caption: Some(title.to_owned()),
                subcaption: Some(subtitle.to_owned()),
                ..IMessageAppLayout::default()
            };
            match self
                .inner
                .client
                .update_experience_card(
                    &card.linq_message_id,
                    experience.clone(),
                    layout,
                    Some(title),
                )
                .await
            {
                Ok(()) => return,
                Err(error) => {
                    tracing::warn!(%error, message_id = %card.linq_message_id, "failed to update linq artifact card in place; sending fresh card");
                }
            }
        }
        match self
            .send_content(
                binding,
                MessageContent::experience(experience),
                force_notify,
            )
            .await
        {
            Ok(sent) if !sent.message_id.is_empty() && !sent.chat_id.is_empty() => {
                let key = format!("{}|{}", sent.chat_id, target.key());
                self.mutate_state(|s| {
                    s.note_card(
                        key,
                        ArtifactCardRecord {
                            linq_message_id: sent.message_id,
                            chat_id: sent.chat_id,
                            url,
                            title: title.to_owned(),
                        },
                    );
                    ((), true)
                });
            }
            Ok(_) => {}
            Err(error) => self.handle_send_error(&binding.person_hex, &error),
        }
    }

    async fn send_content(
        &self,
        binding: &PersonBinding,
        content: MessageContent,
        force_notify: bool,
    ) -> Result<SentMessageInfo, LinqError> {
        let existing_chat = self
            .inner
            .state
            .lock_recover()
            .binding_for_person(&binding.person_hex)
            .and_then(|b| b.chat_id.clone());
        let sent = if let Some(cid) = existing_chat {
            self.inner
                .client
                .send_to_chat(&cid, content, force_notify)
                .await?
        } else {
            self.inner
                .client
                .send_message(
                    &binding.phone_number,
                    self.inner.from_number.as_deref(),
                    content,
                    force_notify,
                )
                .await?
        };
        if !sent.chat_id.is_empty() {
            self.mutate_state(|s| {
                if let Some(b) = s.binding_for_person_mut(&binding.person_hex)
                    && b.chat_id.as_deref() != Some(sent.chat_id.as_str())
                {
                    b.chat_id = Some(sent.chat_id.clone());
                    return ((), true);
                }
                ((), false)
            });
        }
        Ok(sent)
    }

    fn handle_send_error(&self, person_hex: &str, error: &LinqError) {
        if error.is_opted_out() {
            self.mutate_state(|s| {
                if let Some(b) = s.binding_for_person_mut(person_hex) {
                    b.opted_out = true;
                    return ((), true);
                }
                ((), false)
            });
            tracing::info!(
                person = person_hex,
                "linq returned 2024 opted-out; pausing sends"
            );
        } else {
            tracing::warn!(%error, person = person_hex, "linq outbound send failed");
        }
    }

    async fn person_device(&self, workspace: &str, person: [u8; 32]) -> Option<[u8; 32]> {
        let state = self.inner.workspaces.state(workspace).await?;
        state
            .certificates()
            .into_iter()
            .find(|cert| cert.user_public_key == person)
            .map(|cert| cert.device_public_key)
    }

    async fn invoke_as_person(
        &self,
        binding: &PersonBinding,
        person: [u8; 32],
        target: RemoteActionTarget,
        args: Map<String, Value>,
    ) -> Result<Value, String> {
        let _workspace_id = WorkspaceId::parse(&binding.workspace)
            .ok_or_else(|| "invalid workspace id".to_owned())?;
        let device = self
            .person_device(&binding.workspace, person)
            .await
            .ok_or_else(|| "person is admitted on no device".to_owned())?;
        let caller = Caller::authenticated(person, device).in_workspace(binding.workspace.clone());
        let request = InvokeRequest {
            invocation: InvocationId::new(),
            target,
            argument: InvokeArgument::Json(args),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
            asks: false,
        };
        let pending = self
            .inner
            .workspaces
            .providers()
            .invoke(&caller, request)
            .ok_or_else(|| "no provider answers this workspace action".to_owned())?;
        let receipt = pending
            .await
            .ok_or_else(|| "workspace action was dropped unanswered".to_owned())?
            .map_err(|e| e.to_string())?;
        match receipt.status {
            ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or(Value::Null)),
            ReceiptStatus::Accepted => Ok(Value::Null),
            ReceiptStatus::Failed { error } => Err(error.message),
            ReceiptStatus::Rejected { error } => Err(error.to_string()),
            ReceiptStatus::Cancelled { message } => {
                Err(message.unwrap_or_else(|| "action cancelled".to_owned()))
            }
        }
    }

    async fn post_person_message(
        &self,
        binding: &PersonBinding,
        text: &str,
        _parent: Option<&str>,
    ) -> Result<String, String> {
        let person = decode_person(&binding.person_hex)?;
        let assistant = assistant_of(&self.inner.workspaces, &binding.workspace, &person)
            .await?
            .ok_or_else(|| "person keeps no assistant in this workspace".to_owned())?;
        let mut args = Map::new();
        args.insert(
            "who".into(),
            json!(MemberId::agent(assistant.id.0, binding.person_hex.as_str())),
        );
        args.insert("body".into(), json!(text));
        let target = RemoteActionTarget {
            provider: CHAT.to_owned(),
            address: ActionAddress::new(CHAT_CONVERSATIONS_RESOURCE, CHAT_WRITE_TO_ACTION),
        };
        let output = self.invoke_as_person(binding, person, target, args).await?;
        let msg_id = output
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map_or_else(
                || format!("imsg-{}", uuid::Uuid::new_v4().simple()),
                str::to_owned,
            );
        Ok(msg_id)
    }

    async fn invoke_stored_action(
        &self,
        binding: &PersonBinding,
        action: &StoredAction,
    ) -> Result<(), String> {
        let person = decode_person(&binding.person_hex)?;
        let target = RemoteActionTarget {
            provider: action.app.clone(),
            address: ActionAddress::new(action.resource.clone(), action.action.clone()),
        };
        self.invoke_as_person(binding, person, target, action.arguments.clone())
            .await
            .map(drop)
    }

    async fn resolve_assistant_number(&self) -> Option<String> {
        let cached = self.inner.resolved_from.lock_recover().clone();
        if let Some(cached) = cached {
            return Some(cached);
        }
        let numbers = match self.inner.client.list_phone_numbers().await {
            Ok(numbers) => numbers,
            Err(error) => {
                tracing::warn!(%error, "failed to list Linq phone numbers");
                return None;
            }
        };
        let picked = numbers
            .iter()
            .find(|n| {
                n.line_status.eq_ignore_ascii_case("ACTIVE")
                    && n.line_type.eq_ignore_ascii_case("iMessage")
                    && n.reputation
                        .as_ref()
                        .is_none_or(|r| r.state.eq_ignore_ascii_case("HEALTHY"))
            })
            .or_else(|| {
                numbers
                    .iter()
                    .find(|n| n.line_status.eq_ignore_ascii_case("ACTIVE"))
            })
            .or_else(|| numbers.first())
            .map(|n| n.phone_number.trim().to_owned())
            .filter(|n| !n.is_empty());
        if let Some(ref num) = picked {
            *self.inner.resolved_from.lock_recover() = Some(num.clone());
        }
        picked
    }

    fn status_for(&self, person: [u8; 32], assistant_number: Option<String>) -> IMessageStatus {
        let person_hex = hex::encode(person);
        let now_ms = tilo_clock::unix_now_ms_i64();
        let (binding, pending) = self.mutate_state(|s| {
            let pruned = s.prune_link_state(now_ms);
            let b = s.binding_for_person(&person_hex).cloned();
            let p = s
                .pending_links
                .iter()
                .find(|p| p.person_hex == person_hex && p.expires_at_ms > now_ms)
                .cloned();
            ((b, p), pruned)
        });
        let pending_wire = pending.map(|p| {
            let body = format!("Connect Tilo {}", p.display_code);
            let sms_url = assistant_number
                .as_deref()
                .map(|n| format!("sms:{n}?&body={}", encode_query(&body)))
                .unwrap_or_default();
            PendingLink {
                code: p.display_code,
                expires_at_ms: p.expires_at_ms,
                sms_url,
                message_body: body,
            }
        });
        IMessageStatus {
            available: true,
            assistant_number,
            connected_phone: binding.as_ref().map(|b| b.phone_number.clone()),
            workspace: binding.as_ref().map(|b| b.workspace.clone()),
            opted_out: binding.as_ref().is_some_and(|b| b.opted_out),
            pending: pending_wire,
        }
    }

    pub async fn status(&self, person: [u8; 32]) -> IMessageStatus {
        let num = self.resolve_assistant_number().await;
        self.status_for(person, num)
    }

    /// Start Flow 1 (app -> iMessage) pairing by issuing a single-use code for `person`.
    ///
    /// # Errors
    /// Returns an error when no active iMessage phone number is configured or randomness fails.
    pub async fn begin_link(
        &self,
        person: [u8; 32],
        workspace: String,
    ) -> Result<IMessageStatus, String> {
        let assistant_number = self
            .resolve_assistant_number()
            .await
            .ok_or_else(|| "no active iMessage line is available on this server yet".to_owned())?;
        let (normalized_code, display_code) = generate_link_code()?;
        let now_ms = tilo_clock::unix_now_ms_i64();
        let person_hex = hex::encode(person);
        self.mutate_state(|s| {
            s.prune_link_state(now_ms);
            s.pending_links.retain(|p| p.person_hex != person_hex);
            push_bounded(
                &mut s.pending_links,
                PendingLinkRecord {
                    person_hex,
                    workspace,
                    normalized_code,
                    display_code,
                    expires_at_ms: now_ms.saturating_add(LINK_TTL_MS),
                },
                MAX_PENDING_LINKS,
            );
            ((), true)
        });
        Ok(self.status_for(person, Some(assistant_number)))
    }

    #[must_use]
    pub fn cancel_pairing(&self, person: [u8; 32]) -> IMessageStatus {
        let person_hex = hex::encode(person);
        self.mutate_state(|s| {
            let n = s.pending_links.len();
            s.pending_links.retain(|p| p.person_hex != person_hex);
            ((), s.pending_links.len() != n)
        });
        let cached = self.inner.resolved_from.lock_recover().clone();
        self.status_for(person, cached)
    }

    /// Inspect an unexpired Flow 2 (iMessage -> app) claim link token.
    ///
    /// # Errors
    /// Returns an error when the token is unknown or expired.
    pub fn inspect_claim(&self, token: &str) -> Result<ClaimPreview, String> {
        let now_ms = tilo_clock::unix_now_ms_i64();
        let claim = self
            .inner
            .state
            .lock_recover()
            .pending_claims
            .iter()
            .find(|c| c.token == token && c.expires_at_ms > now_ms)
            .cloned()
            .ok_or_else(|| EXPIRED_CLAIM_ERR.to_owned())?;
        Ok(ClaimPreview {
            token: claim.token,
            phone_number: claim.phone_number,
            expires_at_ms: claim.expires_at_ms,
        })
    }

    /// Confirm an unexpired Flow 2 claim token and atomically bind the sender's phone to `person`.
    ///
    /// # Errors
    /// Returns an error when the token is unknown or expired.
    pub async fn confirm_claim(
        &self,
        person: [u8; 32],
        workspace: String,
        token: String,
    ) -> Result<IMessageStatus, String> {
        let now_ms = tilo_clock::unix_now_ms_i64();
        let person_hex = hex::encode(person);
        let claim = self
            .mutate_state(|s| {
                s.prune_link_state(now_ms);
                let Some(idx) = s
                    .pending_claims
                    .iter()
                    .position(|c| c.token == token && c.expires_at_ms > now_ms)
                else {
                    return (None, false);
                };
                let c = s.pending_claims.remove(idx);
                let cid = (!c.chat_id.is_empty()).then_some(c.chat_id.clone());
                s.upsert_binding(person_hex, workspace, c.phone_number.clone(), cid);
                (Some(c), true)
            })
            .ok_or_else(|| EXPIRED_CLAIM_ERR.to_owned())?;
        self.inner
            .unbound_replies
            .lock_recover()
            .remove(&claim.phone_number);
        self.send_plain_reply(
            &claim.phone_number,
            &claim.chat_id,
            plain_text(CONNECTED_WELCOME),
        )
        .await;
        let num = self.resolve_assistant_number().await;
        Ok(self.status_for(person, num))
    }

    #[must_use]
    pub fn disconnect(&self, person: [u8; 32]) -> IMessageStatus {
        let person_hex = hex::encode(person);
        self.mutate_state(|s| {
            let before = (s.bindings.len(), s.pending_links.len());
            s.bindings.retain(|b| b.person_hex != person_hex);
            s.pending_links.retain(|p| p.person_hex != person_hex);
            ((), before != (s.bindings.len(), s.pending_links.len()))
        });
        let cached = self.inner.resolved_from.lock_recover().clone();
        self.status_for(person, cached)
    }

    async fn try_complete_link(&self, msg: &InboundMessage, code: &str, now_ms: i64) -> bool {
        if let Some(&(win, count)) = self
            .inner
            .link_misses
            .lock_recover()
            .get(&msg.sender_handle)
            && now_ms.saturating_sub(win) < LINK_MISS_WINDOW_MS
            && count >= MAX_LINK_MISSES_PER_SENDER
        {
            return false;
        }
        let matched = self.mutate_state(|s| {
            s.prune_link_state(now_ms);
            let pos = s
                .pending_links
                .iter()
                .position(|p| p.normalized_code == code && p.expires_at_ms > now_ms);
            let Some(idx) = pos else {
                return (false, false);
            };
            let rec = s.pending_links.remove(idx);
            let cid = (!msg.chat_id.is_empty()).then_some(msg.chat_id.clone());
            s.upsert_binding(
                rec.person_hex,
                rec.workspace,
                msg.sender_handle.clone(),
                cid,
            );
            (true, true)
        });
        if !matched {
            self.inner
                .link_misses
                .lock_recover()
                .entry(msg.sender_handle.clone())
                .and_modify(|entry| {
                    if now_ms.saturating_sub(entry.0) >= LINK_MISS_WINDOW_MS {
                        *entry = (now_ms, 1);
                    } else {
                        entry.1 = entry.1.saturating_add(1);
                    }
                })
                .or_insert((now_ms, 1));
            return false;
        }
        self.inner
            .link_misses
            .lock_recover()
            .remove(&msg.sender_handle);
        if !msg.chat_id.is_empty() {
            let _ = tilo_failure::ignored!(
                "best-effort iMessage read receipt on completed pairing",
                self.inner.client.mark_read(&msg.chat_id).await
            );
        }
        self.send_plain_reply(
            &msg.sender_handle,
            &msg.chat_id,
            plain_text(CONNECTED_WELCOME),
        )
        .await;
        true
    }

    async fn reply_unbound_claim(&self, msg: &InboundMessage, now_ms: i64) {
        let sender = msg.sender_handle.trim();
        if sender.is_empty() {
            return;
        }
        {
            let mut replies = self.inner.unbound_replies.lock_recover();
            if replies
                .get(sender)
                .is_some_and(|&ts| now_ms.saturating_sub(ts) < UNBOUND_REPLY_COOLDOWN_MS)
            {
                return;
            }
            if replies.len() >= MAX_PENDING_CLAIMS {
                replies.retain(|_, ts| now_ms.saturating_sub(*ts) < UNBOUND_REPLY_COOLDOWN_MS);
            }
            replies.insert(sender.to_owned(), now_ms);
        }
        let token = match generate_claim_token() {
            Ok(token) => token,
            Err(error) => {
                tracing::warn!(%error, "failed to generate linq claim token");
                return;
            }
        };
        let expires_at_ms = now_ms.saturating_add(CLAIM_TTL_MS);
        self.mutate_state(|s| {
            s.prune_link_state(now_ms);
            s.pending_claims.retain(|c| c.phone_number != sender);
            push_bounded(
                &mut s.pending_claims,
                PendingClaimRecord {
                    token: token.clone(),
                    phone_number: sender.to_owned(),
                    chat_id: msg.chat_id.clone(),
                    expires_at_ms,
                },
                MAX_PENDING_CLAIMS,
            );
            ((), true)
        });
        if !msg.chat_id.is_empty() {
            let _ = tilo_failure::ignored!(
                "best-effort iMessage read receipt on unbound claim reply",
                self.inner.client.mark_read(&msg.chat_id).await
            );
        }
        let url = format!(
            "{}/open/v1?connect=imessage&token={}",
            self.inner.site_origin.trim_end_matches('/'),
            encode_query(&token)
        );
        let content = MessageContent::parts(vec![
            MessagePart::Text {
                value: "Hi! Tap below to connect this number to your Tilo Assistant:".into(),
                text_decorations: Vec::new(),
            },
            MessagePart::Link { value: url },
        ]);
        self.send_plain_reply(sender, &msg.chat_id, content).await;
    }

    async fn send_plain_reply(&self, phone_number: &str, chat_id: &str, content: MessageContent) {
        let res = if chat_id.is_empty() {
            let from = self.resolve_assistant_number().await;
            self.inner
                .client
                .send_message(phone_number, from.as_deref(), content, false)
                .await
        } else {
            self.inner
                .client
                .send_to_chat(chat_id, content, false)
                .await
        };
        if let Err(error) = res {
            tracing::warn!(%error, chat_id = %chat_id, "linq pairing reply failed");
        }
    }
}

enum IMessageCaller {
    Person([u8; 32]),
    Agent([u8; 32]),
}

fn authorize_imessage_caller(call: WorkspaceCall<'_>) -> Result<IMessageCaller, ActionCallError> {
    if let Ok(person) = asking_person(call.caller, call.certificate, call.workspace) {
        return Ok(IMessageCaller::Person(person));
    }
    call.workspace.ok_or(ActionCallError::UnknownAction)?;
    let acting = call.caller.acting();
    let (_, Some(person_hex)) = (acting.agent_id(), acting.acted_for_person()) else {
        return Err(ActionCallError::UnknownAction);
    };
    let person = decode_person(person_hex).map_err(|_| ActionCallError::UnknownAction)?;
    let certified = call.certificate.is_some_and(|cert| {
        cert.user_public_key == person
            && call.caller.device_public_key() == Some(&cert.device_public_key)
            && call.caller.user_public_key() == Some(&cert.user_public_key)
    });
    if !certified {
        return Err(ActionCallError::UnknownAction);
    }
    Ok(IMessageCaller::Agent(person))
}

const IMESSAGE_PUBLISHER: Publisher = Publisher {
    provider: person_imessage::PROVIDER,
    kind: person_imessage::RESOURCE,
};

fn imessage_opt_workspace_params() -> Vec<ActionParam> {
    vec![ActionParam::optional(
        "workspace",
        ParamType::Text,
        "Optional workspace id to bind; defaults to the caller's current workspace.",
    )]
}

fn imessage_inspect_params() -> Vec<ActionParam> {
    vec![ActionParam::required(
        "token",
        ParamType::Text,
        "Single-use iMessage claim link token.",
    )]
}

fn imessage_confirm_params() -> Vec<ActionParam> {
    vec![
        ActionParam::required(
            "token",
            ParamType::Text,
            "Single-use iMessage claim link token.",
        ),
        ActionParam::optional(
            "workspace",
            ParamType::Text,
            "Optional workspace id to bind; defaults to the caller's current workspace.",
        ),
    ]
}

const IMESSAGE_SHARED_VERBS: [Verb; 3] = [
    Verb {
        id: person_imessage::STATUS,
        label: "Read iMessage connection status, assistant number, and any active pairing code",
        check: "",
        kind: ActionKind::Read,
        params: Vec::new,
    },
    Verb {
        id: person_imessage::BEGIN_LINK,
        label: "Start connecting iMessage by minting a single-use pairing code and sms: link",
        check: "",
        kind: ActionKind::Undoable,
        params: imessage_opt_workspace_params,
    },
    Verb {
        id: person_imessage::CANCEL_LINK,
        label: "Cancel an active unfinished iMessage pairing code",
        check: "",
        kind: ActionKind::Undoable,
        params: Vec::new,
    },
];

const IMESSAGE_PERSON_VERBS: [Verb; 3] = [
    Verb {
        id: person_imessage::INSPECT_CLAIM,
        label: "Preview an incoming iMessage claim link before confirming",
        check: "",
        kind: ActionKind::Read,
        params: imessage_inspect_params,
    },
    Verb {
        id: person_imessage::CONFIRM_CLAIM,
        label: "Confirm an incoming iMessage claim link and bind the phone number",
        check: "",
        kind: ActionKind::Undoable,
        params: imessage_confirm_params,
    },
    Verb {
        id: person_imessage::DISCONNECT,
        label: "Disconnect the bound iMessage phone number from Tilo Assistant",
        check: "",
        kind: ActionKind::Undoable,
        params: Vec::new,
    },
];

fn imessage_verbs(include_person_only: bool) -> Vec<&'static Verb> {
    let mut verbs: Vec<&'static Verb> = IMESSAGE_SHARED_VERBS.iter().collect();
    if include_person_only {
        verbs.extend(IMESSAGE_PERSON_VERBS.iter());
    }
    verbs
}

fn argument_or_default<T: serde::de::DeserializeOwned + Default>(
    request: &InvokeRequest,
    what: &str,
) -> Result<T, ActionCallError> {
    if matches!(request.argument, InvokeArgument::None) {
        return Ok(T::default());
    }
    action_argument(request, what)
}

impl IMessagePort for LinqBridge {
    fn status(
        &self,
        person: [u8; 32],
    ) -> Pin<Box<dyn Future<Output = IMessageStatus> + Send + '_>> {
        Box::pin(Self::status(self, person))
    }

    fn begin_link(
        &self,
        person: [u8; 32],
        workspace: String,
    ) -> Pin<Box<dyn Future<Output = Result<IMessageStatus, String>> + Send + '_>> {
        Box::pin(Self::begin_link(self, person, workspace))
    }

    fn cancel_pairing(&self, person: [u8; 32]) -> IMessageStatus {
        Self::cancel_pairing(self, person)
    }

    fn inspect_claim(&self, token: &str) -> Result<ClaimPreview, String> {
        Self::inspect_claim(self, token)
    }

    fn confirm_claim(
        &self,
        person: [u8; 32],
        workspace: String,
        token: String,
    ) -> Pin<Box<dyn Future<Output = Result<IMessageStatus, String>> + Send + '_>> {
        Box::pin(Self::confirm_claim(self, person, workspace, token))
    }

    fn disconnect(&self, person: [u8; 32]) -> IMessageStatus {
        Self::disconnect(self, person)
    }
}

impl WorkspaceAnswers for LinqBridge {
    fn params(&self, target: &RemoteActionTarget) -> Option<Vec<ActionParam>> {
        if target.provider != person_imessage::PROVIDER
            || target.address.resource != person_imessage::RESOURCE
        {
            return None;
        }
        imessage_verbs(true)
            .into_iter()
            .find(|v| v.id == target.address.action)
            .map(|v| (v.params)())
    }

    fn offer<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        query: &'a CatalogueQuery,
    ) -> Answering<'a, Vec<(CatalogueProvider, Vec<CatalogueRow>)>> {
        Box::pin(async move {
            if query
                .provider
                .as_deref()
                .is_some_and(|wanted| wanted != person_imessage::PROVIDER)
            {
                return Vec::new();
            }
            let Ok(caller) = authorize_imessage_caller(call) else {
                return Vec::new();
            };
            let include_person_only = matches!(caller, IMessageCaller::Person(_));
            let workspace = call.workspace.map(|w| w.to_string()).unwrap_or_default();
            let provider = CatalogueProvider {
                provider: person_imessage::PROVIDER.to_owned(),
                app_id: person_imessage::PROVIDER.to_owned(),
                workspace,
                document_id: String::new(),
                browsable: false,
                live: false,
            };
            let rows = imessage_verbs(include_person_only)
                .into_iter()
                .map(|v| v.row(IMESSAGE_PUBLISHER, person_imessage::RESOURCE, "iMessage"))
                .collect();
            vec![(provider, rows)]
        })
    }

    fn answer<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        request: &'a InvokeRequest,
    ) -> Answering<'a, Result<Answered, ActionCallError>> {
        Box::pin(async move {
            if request.target.provider != person_imessage::PROVIDER
                || request.target.address.resource != person_imessage::RESOURCE
            {
                return Err(ActionCallError::UnknownAction);
            }
            let caller = authorize_imessage_caller(call)?;
            let default_workspace = || {
                call.workspace
                    .map(|w| w.to_string())
                    .ok_or_else(|| ActionCallError::invalid_request("workspace is required"))
            };
            let value = match (request.target.address.action.as_str(), caller) {
                (person_imessage::STATUS, IMessageCaller::Person(p) | IMessageCaller::Agent(p)) => {
                    action_answer(&Ok(self.status(p).await))?
                }
                (
                    person_imessage::BEGIN_LINK,
                    IMessageCaller::Person(p) | IMessageCaller::Agent(p),
                ) => {
                    let arg: BeginLink = argument_or_default(request, "pairing request")?;
                    let ws = match arg.workspace.filter(|w| !w.trim().is_empty()) {
                        Some(w) => w,
                        None => default_workspace()?,
                    };
                    action_answer(&self.begin_link(p, ws).await)?
                }
                (
                    person_imessage::CANCEL_LINK,
                    IMessageCaller::Person(p) | IMessageCaller::Agent(p),
                ) => action_answer(&Ok(self.cancel_pairing(p)))?,
                (person_imessage::INSPECT_CLAIM, IMessageCaller::Person(_)) => {
                    let arg: ClaimToken = action_argument(request, "claim token")?;
                    if arg.token.len() > MAX_CLAIM_TOKEN_BYTES {
                        return Err(ActionCallError::invalid_request("claim token is too long"));
                    }
                    action_answer(&self.inspect_claim(&arg.token))?
                }
                (person_imessage::CONFIRM_CLAIM, IMessageCaller::Person(p)) => {
                    let arg: ClaimToken = action_argument(request, "claim token")?;
                    if arg.token.len() > MAX_CLAIM_TOKEN_BYTES {
                        return Err(ActionCallError::invalid_request("claim token is too long"));
                    }
                    let ws = match arg.workspace.filter(|w| !w.trim().is_empty()) {
                        Some(w) => w,
                        None => default_workspace()?,
                    };
                    action_answer(&self.confirm_claim(p, ws, arg.token).await)?
                }
                (person_imessage::DISCONNECT, IMessageCaller::Person(p)) => {
                    action_answer(&Ok(self.disconnect(p)))?
                }
                _ => return Err(ActionCallError::UnknownAction),
            };
            Ok(Answered::Value(value))
        })
    }
}

impl Outside for LinqBridge {
    fn name(&self) -> &'static str {
        "linq"
    }

    fn tell(&self, person: [u8; 32], told: Told) -> Pin<Box<dyn Future<Output = u32> + Send>> {
        let bridge = self.clone();
        Box::pin(async move {
            let person_hex = hex::encode(person);
            let binding = {
                let s = bridge.inner.state.lock_recover();
                if s.is_line_delivery_limited(bridge.inner.from_number.as_deref()) {
                    None
                } else {
                    s.binding_for_person(&person_hex)
                        .filter(|b| !b.opted_out)
                        .cloned()
                }
            };
            let Some(binding) = binding else {
                return 0;
            };
            let (title, body) = words_outside(&told);
            let force_notify = told.insists.is_some();
            let text = if told.outside {
                if !told.title.trim().is_empty() && told.title.trim() != body.trim() {
                    format!("**{}**\n{body}", told.title.trim())
                } else {
                    body
                }
            } else {
                format!("**{title}** — Open Tilo to view.")
            };
            let sent = bridge
                .send_markdown_text(&binding, &text, None, force_notify, None)
                .await;
            if let Some(about) = &told.about {
                let target = if about.app == CHAT {
                    let item = about
                        .resource
                        .rsplit('/')
                        .next()
                        .unwrap_or(&about.resource)
                        .to_owned();
                    ArtifactTarget::Item {
                        workspace: about.workspace.clone(),
                        item,
                    }
                } else {
                    let record = if about.record.is_empty() {
                        PACKAGE_PRIMARY_RECORD.to_owned()
                    } else {
                        about.record.clone()
                    };
                    ArtifactTarget::Record {
                        workspace: about.workspace.clone(),
                        app: about.app.clone(),
                        record,
                    }
                };
                let card_title = if !told.title.trim().is_empty() && told.outside {
                    told.title.trim()
                } else {
                    "Open in Tilo"
                };
                bridge
                    .send_or_update_artifact_card(
                        &binding,
                        &target,
                        card_title,
                        "Continue live in Tilo Assistant",
                        "Open live",
                        false,
                    )
                    .await;
            }
            if told.outside && !told.actions.is_empty() {
                let workspace = told
                    .about
                    .as_ref()
                    .map_or(binding.workspace.as_str(), |a| a.workspace.as_str());
                let choices: Vec<(String, StoredAction)> = told
                    .actions
                    .iter()
                    .map(|offered| (offered.label.clone(), StoredAction::from_offered(offered)))
                    .collect();
                bridge
                    .deliver_action_controls(
                        &binding,
                        workspace,
                        &told.id,
                        sent.as_deref(),
                        &choices,
                    )
                    .await;
            }
            u32::from(sent.is_some())
        })
    }
}

fn plain_text(text: &str) -> MessageContent {
    MessageContent::parts(vec![MessagePart::Text {
        value: text.to_owned(),
        text_decorations: Vec::new(),
    }])
}

fn generate_link_code() -> Result<(String, String), String> {
    let (rng, len) = (SystemRandom::new(), CODE_ALPHABET.len());
    let limit = 256usize
        .checked_div(len)
        .and_then(|q| q.checked_mul(len))
        .unwrap_or(len);
    for _ in 0..32 {
        let (mut buf, mut raw) = ([0u8; 32], String::with_capacity(LINK_CODE_LEN));
        while raw.len() < LINK_CODE_LEN {
            rng.fill(&mut buf)
                .map_err(|_| "system randomness unavailable".to_owned())?;
            for byte in buf {
                let v = usize::from(byte);
                if v < limit
                    && let Some(&ch) = CODE_ALPHABET.get(v.checked_rem(len).unwrap_or(0))
                {
                    raw.push(char::from(ch));
                    if raw.len() == LINK_CODE_LEN {
                        break;
                    }
                }
            }
        }
        if raw.bytes().any(|b| b.is_ascii_uppercase()) && raw.bytes().any(|b| b.is_ascii_digit()) {
            let display = format!(
                "{}-{}",
                raw.get(..4).unwrap_or(""),
                raw.get(4..).unwrap_or("")
            );
            return Ok((raw, display));
        }
    }
    Err("could not generate pairing code".to_owned())
}

fn generate_claim_token() -> Result<String, String> {
    let mut bytes = [0u8; 24];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "system randomness unavailable".to_owned())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Extract a candidate 8-char pairing code (`XXXX-XXXX` or containing a digit).
pub(crate) fn extract_link_code(text: &str) -> Option<String> {
    for raw in text.split_whitespace() {
        let trimmed = raw.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        let dashed = trimmed.len() == 9 && trimmed.as_bytes().get(4) == Some(&b'-');
        let cleaned: String = trimmed
            .chars()
            .filter(|&c| c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if cleaned.len() == LINK_CODE_LEN
            && cleaned.bytes().all(|b| CODE_ALPHABET.contains(&b))
            && (dashed || cleaned.bytes().any(|b| b.is_ascii_digit()))
        {
            return Some(cleaned);
        }
    }
    None
}

fn extract_chat_artifact(
    workspace: &str,
    conversation: &str,
    record: &str,
    fields: &Map<String, Value>,
) -> Option<OutboundArtifact> {
    if let Some(share) = fields.get("live_share").and_then(Value::as_object)
        && !share.get("ended").and_then(Value::as_bool).unwrap_or(false)
        && let Some(window) = share
            .get("window")
            .and_then(Value::as_str)
            .filter(|w| !w.is_empty())
    {
        let app_name = share
            .get("app_name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Tilo");
        let title = share
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(app_name)
            .to_owned();
        return Some(OutboundArtifact {
            target: ArtifactTarget::Item {
                workspace: workspace.to_owned(),
                item: window.to_owned(),
            },
            title,
            subtitle: format!("Live {app_name} · Tap to co-edit in Tilo"),
        });
    }
    if fields
        .get("sent_view")
        .and_then(Value::as_str)
        .is_some_and(|v| !v.trim().is_empty())
    {
        return Some(OutboundArtifact {
            target: ArtifactTarget::View {
                workspace: workspace.to_owned(),
                message: record.to_owned(),
                conversation: conversation.to_owned(),
            },
            title: "Live view".to_owned(),
            subtitle: "Live view · Updates automatically in Tilo".to_owned(),
        });
    }
    None
}

fn decode_person(hex_str: &str) -> Result<[u8; 32], String> {
    let bytes = hex::decode(hex_str).map_err(|_| "invalid person root hex".to_owned())?;
    bytes
        .try_into()
        .map_err(|_| "invalid person root hex".to_owned())
}
