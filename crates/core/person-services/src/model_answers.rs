//! A person's own model answers on the host.
//!
//! Whatever this host runs for a person that needs a model asks here and
//! nowhere else: an agent's turn, a part of a task handed on, a judging
//! filter, a summary. It asks for a person and a kind of work
//! ([`Interaction`]). The host reads that person's own choice (the model they
//! chose for the kind, else their default), takes the provider's key from
//! the entry of the workspace's vault the provider names, at that moment and
//! with the use written down, asks the provider, and hands the answer back as it streams,
//! with what it cost ([`ModelResponse::cost_micros`]).
//!
//! The key is read in here and goes to the provider's request alone
//! ([`ProviderCall::key`]). No answer, refusal, log line or `Debug` output
//! carries it, and nothing on the action service reads it: the store's own
//! actions refuse every agent and answer only whether a key is kept.
//!
//! There is no model of the host's own behind this. A person who linked none
//! is refused with a reason they can act on ([`ModelRefusal`]), never
//! answered by a model somebody else pays for.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_provider_config::EndpointLocation;
use agent_provider_config::protocol::{
    Content, ErrorKind, Message, ModelError, ModelRequest, ModelResponse, Role, StreamEvent,
    ToolChoice,
};
pub use agent_provider_config::{
    Interaction, ModelDescriptor, ProviderProfile, ProviderProtocol, protocol,
};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, InvokeRequest, ReceiptStatus, UpdateMark,
};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_clock::time::Instant;
use tilo_history::FluentArgs;
use tilo_lock::RwLockRecover as _;
use tilo_server_protocol::WorkspaceId;

use crate::person_device_context::analysis::AnalysisInput;
use crate::person_settings::{ProviderKeys, key_kept, provider_config};
use tilo_actions::remote::person_device_context::AnalysisHold;

pub mod destinations;
pub use destinations::{AllowedDestination, DestinationPolicy};
mod kept;
mod review;
pub use review::{ModelReview, ProfileLimits};
#[cfg(feature = "agents")]
mod live;
#[cfg(any(test, feature = "test-support"))]
pub mod scripted;
mod spend;
pub use spend::{SpendError, Spender, TurnBudget};
#[cfg(test)]
mod tests;
#[cfg(all(test, feature = "agents"))]
mod wire_tests;

/// How often a call a thread waits for looks whether it was stopped: at once
/// to a person, and seldom enough to cost nothing.
const STOP_LOOK: Duration = Duration::from_millis(25);
const GEMINI_DECISION_MODEL: &str = "gemini-decision-1";
const GEMINI_DECISIONS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/decisions";

/// Where a call's stream goes as it arrives: text and reasoning to show, and
/// a tool call's arguments as they grow. Presentation only: the answer the
/// call returns is what counts, and only its tool calls may run.
pub type Events<'a> = &'a mut (dyn FnMut(StreamEvent) + Send);

/// A provider's answer on its way.
pub type ProviderFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ModelResponse, ModelError>> + Send + 'a>>;

/// Why a person's model did not answer.
///
/// Each reason is typed, so whoever asked can show it where the person will
/// see it ([`Self::words`]) and decide what to do next ([`Self::code`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModelRefusal {
    /// The person chose no model for this kind of work and has no default,
    /// nor, for a kind of their main thread, a model for its other kind.
    NoModelLinked {
        /// The kind of work asked for.
        kind: Interaction,
    },
    /// The model the person chose for this kind of work cannot be used: its
    /// provider is switched off, or no longer offers it. Their default is
    /// not asked in its place, since they chose this one.
    ChoiceUnusable {
        /// The kind of work asked for.
        kind: Interaction,
        /// The provider, as the person named it.
        provider: String,
        /// The model they chose.
        model: String,
    },
    /// The provider has no key in the person's vault.
    NoKey {
        /// The provider, as the person named it.
        provider: String,
    },
    /// The provider is reached by signing in to an account, and that
    /// sign-in is gone: never made here, or ended by its account.
    SignedOut {
        /// The provider, as the person named it.
        provider: String,
    },
    /// A model one of the person's devices runs cannot be reached: that device is offline, so
    /// nothing answers until it is back. Another model is never asked in its place.
    DeviceOffline {
        /// The device, as its person named it.
        device: String,
    },
    /// The provider's address is not one this host calls: only a provider on
    /// the public internet, over TLS, unless the host's operator lets its
    /// people name others ([`Workspaces::call_private_model_addresses`]).
    AddressRefused {
        /// The provider, as the person named it.
        provider: String,
    },
    /// The request carries something the chosen model does not take.
    CannotTake {
        /// The model, as the person reads its name.
        model: String,
        /// What it does not take.
        what: Input,
    },
    /// The workspace the work is in does not let its content go to this
    /// provider.
    WorkspaceRefuses {
        /// The provider, as the person named it.
        provider: String,
        /// Sanitized destination that was blocked by workspace policy.
        destination: String,
        /// Allowed alternative providers currently configured and reachable.
        allowed_alternatives: Vec<String>,
    },
    /// The agent the call is for, or the piece of its work the call belongs
    /// to, has used what its person lets it spend in a day.
    DayLimitReached {
        /// The agent, or the piece of its work, as its person named it.
        agent: String,
        /// The most it may spend in a day, in millionths of the currency.
        limit_micros: u64,
        /// What it has spent today.
        spent_micros: u64,
    },
    /// A call's estimated cost at the requested output limit exceeds
    /// what remains after earlier answers and calls still in flight.
    InsufficientBudget {
        /// The estimated charge in millionths of the currency.
        estimated_micros: u64,
        /// The amount still available for this call.
        remaining_micros: u64,
    },
    /// The spending file could not be read, so capped calls fail closed.
    SpendUnreadable,
    /// The person's settings or their vault could not be read.
    SettingsUnreadable,
    /// The provider was asked and gave no answer: its own failure, the
    /// deadline, or the call cancelled.
    Provider(ModelError),
    /// The provider was asked and turned the person's key away, or the
    /// key's account: the key is wrong, may not do what was asked, or its
    /// account has no credit left. Only the person mends that, so the words
    /// name the provider and say what helps.
    KeyRefused {
        /// The provider, as the person named it.
        provider: String,
        /// The provider's failure, under its own kind.
        error: ModelError,
    },
}

impl ModelRefusal {
    /// The reason's stable name, for whoever decides by it.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NoModelLinked { .. } => "no-model-linked",
            Self::ChoiceUnusable { .. } => "choice-unusable",
            Self::NoKey { .. } => "no-key",
            Self::SignedOut { .. } => "signed-out",
            Self::AddressRefused { .. } => "address-refused",
            Self::DeviceOffline { .. } => "device-offline",
            Self::CannotTake { .. } => "cannot-take",
            Self::WorkspaceRefuses { .. } => "workspace-refuses",
            Self::DayLimitReached { .. } => "day-limit",
            Self::InsufficientBudget { .. } => "insufficient-budget",
            Self::SpendUnreadable => "spend-unreadable",
            Self::SettingsUnreadable => "settings-unreadable",
            Self::Provider(_) | Self::KeyRefused { .. } => "provider",
        }
    }

    /// A provider's failure as the refusal: under the provider's name where
    /// it is of the person's key or of the key's account.
    fn of_provider(provider: &str, error: ModelError) -> Self {
        match error.kind {
            ErrorKind::Authentication
            | ErrorKind::PermissionDenied
            | ErrorKind::CreditsExhausted => Self::KeyRefused {
                provider: provider.to_owned(),
                error,
            },
            _ => Self::Provider(error),
        }
    }

    /// The reason in words the person can act on, in `language` (a BCP 47
    /// tag; the host's source language for one it has no catalogue of).
    #[must_use]
    pub fn words(&self, language: Option<&str>) -> String {
        let mut args = FluentArgs::new();
        let key = match self {
            Self::NoModelLinked { .. } => "model-none-linked",
            Self::ChoiceUnusable {
                provider, model, ..
            } => {
                args.set("model", model.as_str());
                // A provider the person removed since has no name to say.
                if provider.is_empty() {
                    "model-choice-gone"
                } else {
                    args.set("provider", provider.as_str());
                    "model-choice-unusable"
                }
            }
            Self::NoKey { provider } => {
                args.set("provider", provider.as_str());
                "model-no-key"
            }
            Self::SignedOut { provider } => {
                args.set("provider", provider.as_str());
                "model-signed-out"
            }
            Self::AddressRefused { provider } => {
                args.set("provider", provider.as_str());
                "model-address-refused"
            }
            Self::DeviceOffline { device } => {
                args.set("device", device.as_str());
                "model-device-offline"
            }
            Self::CannotTake {
                model,
                what: Input::Picture,
            } => {
                args.set("model", model.as_str());
                "model-cannot-take-picture"
            }
            Self::CannotTake {
                model,
                what: Input::Tools,
            } => {
                args.set("model", model.as_str());
                "model-cannot-take-tools"
            }
            Self::WorkspaceRefuses {
                provider,
                destination,
                allowed_alternatives,
            } => {
                args.set("provider", provider.as_str());
                let mut parts = vec![tilo_workspace_service::i18n::message(
                    language,
                    "model-workspace-refuses",
                    &args,
                )];
                if !destination.is_empty() {
                    parts.push(format!("Blocked destination: {destination}."));
                }
                if !allowed_alternatives.is_empty() {
                    parts.push(format!(
                        "Allowed alternatives: {}.",
                        allowed_alternatives.join(", ")
                    ));
                }
                return parts.join(" ");
            }
            Self::DayLimitReached {
                agent,
                limit_micros,
                ..
            } => {
                args.set("agent", agent.as_str());
                args.set("limit", money(*limit_micros));
                "model-day-limit"
            }
            Self::InsufficientBudget {
                estimated_micros,
                remaining_micros,
            } => return budget_refusal(*estimated_micros, *remaining_micros),
            Self::SpendUnreadable => {
                return "Your spending history could not be read, so capped model calls are paused rather than resetting today's limit.".to_owned();
            }
            Self::SettingsUnreadable => "model-settings-unreadable",
            Self::KeyRefused { provider, error } => {
                args.set("provider", provider.as_str());
                match error.kind {
                    ErrorKind::PermissionDenied => "model-key-not-allowed",
                    ErrorKind::CreditsExhausted => "model-key-no-credit",
                    _ => "model-key-refused",
                }
            }
            Self::Provider(error) => match provider_failure(error.kind) {
                Some(key) => key,
                // Any other failure is already a sentence safe to show: it
                // never carries a credential or the provider's own text.
                None => return error.message.clone(),
            },
        };
        tilo_workspace_service::i18n::message(language, key, &args)
    }

    /// The reason as a model failure, for a caller that reports those: the
    /// same words, under the kind that says what the person does next.
    #[must_use]
    pub fn model_error(&self) -> ModelError {
        self.model_error_in(None)
    }

    /// [`Self::model_error`] with its words in `language` (a BCP 47 tag),
    /// for a caller that knows whom it answers.
    #[must_use]
    pub fn model_error_in(&self, language: Option<&str>) -> ModelError {
        let kind = match self {
            Self::NoModelLinked { .. } | Self::ChoiceUnusable { .. } => ErrorKind::NoProvider,
            Self::NoKey { .. } | Self::SignedOut { .. } => ErrorKind::Authentication,
            Self::AddressRefused { .. }
            | Self::WorkspaceRefuses { .. }
            | Self::DayLimitReached { .. }
            | Self::InsufficientBudget { .. } => ErrorKind::PermissionDenied,
            Self::DeviceOffline { .. } | Self::SpendUnreadable | Self::SettingsUnreadable => {
                ErrorKind::Unavailable
            }
            Self::CannotTake { .. } => ErrorKind::InvalidRequest,
            Self::Provider(error) if provider_failure(error.kind).is_none() => {
                return error.clone();
            }
            // The provider's own kind, with the words that name it.
            Self::KeyRefused { error, .. } | Self::Provider(error) => error.kind,
        };
        ModelError {
            kind,
            message: self.words(language),
        }
    }
}

/// The catalogue message for a provider's failure of `kind` that the person
/// reads as what happened in their terms; `None` for a kind whose own
/// sentence is shown.
const fn provider_failure(kind: ErrorKind) -> Option<&'static str> {
    Some(match kind {
        ErrorKind::TimedOut => "model-timed-out",
        ErrorKind::Cancelled => "model-cancelled",
        ErrorKind::Truncated => "model-truncated",
        ErrorKind::Refused => "model-refused",
        ErrorKind::ContextLimit => "model-context-limit",
        ErrorKind::RateLimited => "model-rate-limited",
        ErrorKind::Unsupported => "model-unsupported",
        _ => return None,
    })
}

fn budget_refusal(estimated_micros: u64, remaining_micros: u64) -> String {
    if remaining_micros == 0 {
        return "I stopped before sending the request because this turn has no remaining budget."
            .to_owned();
    }
    format!(
        "I stopped before sending the request. At the selected output limit it could cost {}, and only {} is available. Reduce the output limit or raise the budget to continue.",
        money(estimated_micros),
        money(remaining_micros),
    )
}

/// `micros` millionths of the currency, as a person reads an amount: `$5`,
/// `$0.42`.
fn money(micros: u64) -> String {
    // A refusal can come down to a fraction of a cent. Show both amounts
    // precisely enough to tell why the request could not be sent.
    if !micros.is_multiple_of(10_000) {
        return format!("${}.{:06}", micros / 1_000_000, micros % 1_000_000)
            .trim_end_matches('0')
            .to_owned();
    }
    let cents = micros / 10_000;
    let (units, hundredths) = (cents / 100, cents % 100);
    if hundredths == 0 {
        format!("${units}")
    } else {
        format!("${units}.{hundredths:02}")
    }
}

impl std::fmt::Display for ModelRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words(None))
    }
}

impl std::error::Error for ModelRefusal {}

/// What a request can carry that not every model takes. A document's pages
/// travel as pictures of them; a recording has no place in a request yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Input {
    /// A picture: a photo, a page of a document, what a window shows.
    Picture,
    /// Tool definitions or an exchange with a tool.
    Tools,
}

/// What answers one kind of a person's work now: the provider as they named
/// it, and the model. Never its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    /// The provider, as the person named it.
    pub provider: String,
    /// The provider's id in the person's settings.
    pub provider_id: String,
    /// How the provider is spoken to.
    pub protocol: ProviderProtocol,
    /// The model, with what its provider says of it (its context size,
    /// whether it reads pictures and calls tools).
    pub model: ModelDescriptor,
}

/// The resolved upload with any narrower route or full profile limits.
/// These never change a descriptor shared with unrelated calls.
pub struct UploadRoute {
    pub linked: Linked,
    pub output_limit: Option<u32>,
    pub profile_limits: Option<ProfileLimits>,
}

impl From<spend::ReserveRefusal> for ModelRefusal {
    fn from(refusal: spend::ReserveRefusal) -> Self {
        match refusal {
            spend::ReserveRefusal::DayLimitReached {
                agent,
                limit_micros,
                spent_micros,
            } => Self::DayLimitReached {
                agent,
                limit_micros,
                spent_micros,
            },
            spend::ReserveRefusal::InsufficientBudget {
                estimated_micros,
                remaining_micros,
            } => Self::InsufficientBudget {
                estimated_micros,
                remaining_micros,
            },
            spend::ReserveRefusal::Unreadable => Self::SpendUnreadable,
        }
    }
}

/// Whether the cost of a model answer is known from provider pricing or unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerCost {
    Known(u64),
    Unknown,
}

impl AnswerCost {
    #[must_use]
    pub const fn micros(self) -> Option<u64> {
        match self {
            Self::Known(m) => Some(m),
            Self::Unknown => None,
        }
    }

    #[must_use]
    pub const fn is_unknown(self) -> bool {
        matches!(self, Self::Unknown)
    }
}

/// A person's answer, and what answered it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Answer {
    /// The model's whole answer. Its [`ModelResponse::cost_micros`] is what
    /// the call cost, in millionths of the currency.
    pub response: ModelResponse,
    /// What answered.
    pub linked: Linked,
    /// What the agent the call was for has spent today, this answer
    /// included, in millionths of the currency; none for a call that
    /// spends no agent's day ([`ModelAnswerer::spending_as`]). Of a call that
    /// spends more than one day, the first.
    pub spent_today_micros: Option<u64>,
    /// Whether the answer's cost is known or came from unpriced model usage.
    pub cost: AnswerCost,
}

impl Answer {
    /// The answer's words, without its reasoning and its tool calls.
    #[must_use]
    pub fn text(&self) -> String {
        self.response
            .message
            .content
            .iter()
            .filter_map(|part| match part {
                Content::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// How long a provider may show nothing before a call to it is let go, so
/// that whoever asked may ask anew: no response headers after the request,
/// and after them no byte of any kind (a piece of the answer, a keep-alive,
/// a ping). A provider that keeps showing something is held to the call's
/// deadline alone, however long it works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quiet {
    /// On a model's calls while none of them has timed out.
    pub first: Duration,
    /// On its calls after one that timed out: longer, so that a provider
    /// that shows nothing while it works is let go of once and not again.
    pub after_silence: Duration,
}

/// One call on its way to a provider: the person's own provider and model,
/// and the request.
pub struct ProviderCall<'a> {
    /// The provider, as the person's settings keep it.
    pub profile: &'a ProviderProfile,
    /// The model asked.
    pub model: &'a ModelDescriptor,
    /// What is asked.
    pub request: &'a ModelRequest,
    /// The caller consumes one JSON object, without tools.
    pub json_object: bool,
    /// Use the private single-delivery transport. Never resend this evidence.
    pub protected: bool,
    /// When the answer is due.
    pub deadline: Instant,
    /// Whether the host's operator lets the provider be at an address off
    /// the public internet.
    pub private_addresses: bool,
    /// How long the provider may show nothing before the call is let go and
    /// ends as timed out ([`Quiet`]); none where the deadline alone bounds
    /// it.
    pub quiet: Option<Duration>,
    key: Option<&'a str>,
}

impl ProviderCall<'_> {
    /// The provider's key from the person's vault, for the request's own
    /// header and nothing else.
    #[must_use]
    pub const fn key(&self) -> Option<&str> {
        self.key
    }
}

impl std::fmt::Debug for ProviderCall<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderCall")
            .field("provider", &self.profile.id)
            .field("model", &self.model.id)
            .field("keyed", &self.key.is_some())
            .finish_non_exhaustive()
    }
}

/// What speaks to providers for this host's people.
pub trait ModelProvider: Send + Sync {
    /// Ask `call`'s provider, handing what streams to `events` as it
    /// arrives. Dropping the answer on its way stops the call.
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a>;

    /// Whether `endpoint` is a provider on the public internet, reached over
    /// TLS: what a person's provider is, unless the host's operator lets
    /// its people name others.
    fn reaches(&self, endpoint: &str) -> bool {
        EndpointLocation::of_endpoint(endpoint) == Some(EndpointLocation::Hosted)
            && endpoint.trim_start().starts_with("https://")
    }
}

/// A host that speaks to no provider.
#[cfg(any(test, not(feature = "agents")))]
struct NoProvider;

#[cfg(any(test, not(feature = "agents")))]
impl ModelProvider for NoProvider {
    fn answer<'a>(&'a self, _: ProviderCall<'a>, _: Events<'a>) -> ProviderFuture<'a> {
        Box::pin(async { Err(ModelError::new(ErrorKind::Unavailable)) })
    }
}

/// What answers people's model calls on this host, and which addresses it
/// calls for them.
pub(super) struct Models {
    provider: std::sync::RwLock<Arc<dyn ModelProvider>>,
    /// Where people sign in to `OpenAI` and reach their plan.
    pub(super) openai: std::sync::RwLock<crate::model_providers::OpenAiSignIn>,
    /// The sign-ins people are in the middle of.
    pub(super) sign_ins: crate::model_providers::SignIns,
    /// The stores model sign-ins are driven through, where a test or an
    /// operator names its own instead of the committed registrations.
    pub(super) oauth: std::sync::RwLock<Option<account_credentials::CredentialStore>>,
    /// The pages `OpenRouter` signs in at, where a test names its own.
    pub(super) openrouter: std::sync::RwLock<Option<(String, String)>>,
    /// Where GitHub, Google and Hugging Face answer who signed in, where a test names its own.
    pub(super) identity: std::sync::RwLock<Option<(String, String, String)>>,
    private_addresses: AtomicBool,
    /// Whether this service runs on a person's own computer, whose Agent models pane links its
    /// choice into the workspaces it keeps ([`Workspaces::on_a_computer`]).
    on_a_computer: AtomicBool,
    /// What each person's agents spent today.
    spend: Arc<spend::Log>,
    /// Per-workspace data-destination allowlists.
    destinations: destinations::Store,
    /// The runtime a caller that cannot wait asynchronously is answered on
    /// ([`ModelAnswerer::answer_blocking`]).
    runtime: Option<tokio::runtime::Handle>,
}

impl Models {
    /// Whether this host calls providers on its own network
    /// ([`Workspaces::call_private_model_addresses`]).
    pub(super) fn private_addresses(&self) -> bool {
        self.private_addresses.load(Ordering::Acquire)
    }

    /// Whether this service runs on a person's own computer ([`Workspaces::on_a_computer`]).
    pub(super) fn on_a_computer(&self) -> bool {
        self.on_a_computer.load(Ordering::Acquire)
    }

    /// Where this server connects for its people's mail: the public
    /// internet, and its own network too while its operator lets it call the
    /// addresses people name. The setting is read anew at every connection,
    /// and the one judge of addresses answers for each.
    pub(super) fn mail_reach(self: &Arc<Self>) -> tilo_account_probe::imap::Reach {
        let models = Arc::clone(self);
        tilo_account_probe::imap::Reach::public_unless(move || models.private_addresses())
    }

    /// Models answered on the runtime this is called on.
    pub(super) fn new() -> Self {
        Self {
            provider: std::sync::RwLock::new(host_provider()),
            openai: std::sync::RwLock::default(),
            sign_ins: crate::model_providers::SignIns::default(),
            oauth: std::sync::RwLock::new(None),
            openrouter: std::sync::RwLock::new(None),
            identity: std::sync::RwLock::new(None),
            private_addresses: AtomicBool::new(false),
            on_a_computer: AtomicBool::new(false),
            spend: Arc::default(),
            destinations: destinations::Store::default(),
            runtime: tokio::runtime::Handle::try_current().ok(),
        }
    }
}

/// What a host asks providers through unless a test scripts them: the model
/// gateway's transport where the host runs agents, nothing elsewhere.
#[cfg(feature = "agents")]
fn host_provider() -> Arc<dyn ModelProvider> {
    Arc::new(live::GatewayProvider::default())
}

#[cfg(not(feature = "agents"))]
fn host_provider() -> Arc<dyn ModelProvider> {
    Arc::new(NoProvider)
}

impl crate::PersonServices {
    /// The model `workspace` chose for `kind` of work, to ask on its behalf:
    /// the one entry everything this host runs in a workspace asks a model
    /// through.
    ///
    /// The handle reads the workspace's choice anew for every call, and its
    /// key again whenever its vault was written since, so it may be kept: a
    /// model a member changes in Settings answers the next call.
    #[must_use]
    pub fn workspace_model(&self, workspace: WorkspaceId, kind: Interaction) -> ModelAnswerer {
        ModelAnswerer {
            models: Arc::clone(&self.inner.models),
            workspaces: self.downgrade(),
            root: self.workspace_root(&workspace.to_string()),
            workspace_dir: self.dir().to_path_buf(),
            kept: Arc::default(),
            kind,
            named: None,
            reviewed: None,
            workspace: Some(workspace),
            spenders: Vec::new(),
            turn_budget: None,
            reserve_micros: None,
            json_object: false,
            scheduled: None,
            analysis: None,
            quiet: None,
        }
    }

    /// The model `person` chose in their own settings store for `kind` of work.
    #[must_use]
    pub fn model_answerer_for(&self, person: [u8; 32], kind: Interaction) -> ModelAnswerer {
        ModelAnswerer {
            models: Arc::clone(&self.inner.models),
            workspaces: self.downgrade(),
            root: self.person_settings_root(&person),
            workspace_dir: self.dir().to_path_buf(),
            kept: Arc::default(),
            kind,
            named: None,
            reviewed: None,
            workspace: None,
            spenders: Vec::new(),
            turn_budget: None,
            reserve_micros: None,
            json_object: false,
            scheduled: None,
            analysis: None,
            quiet: None,
        }
    }

    /// Persist a workspace's model data-destination policy.
    pub fn set_workspace_destinations(
        &self,
        workspace: WorkspaceId,
        policy: DestinationPolicy,
    ) -> std::io::Result<()> {
        self.inner
            .models
            .destinations
            .set(self.dir(), workspace, policy)
    }

    /// Read a workspace's model data-destination policy (`DestinationPolicy::Any` when unset).
    pub fn workspace_destinations(
        &self,
        workspace: &WorkspaceId,
    ) -> std::io::Result<DestinationPolicy> {
        self.inner.models.destinations.get(self.dir(), workspace)
    }

    fn select_tier_model_in(
        &self,
        root: &Path,
        workspace: Option<WorkspaceId>,
        larger: bool,
    ) -> Option<String> {
        if !root.is_dir() {
            return None;
        }
        let config = provider_config(root);
        let policy = workspace
            .and_then(|ws| self.workspace_destinations(&ws).ok())
            .unwrap_or_default();
        if larger {
            select_larger_profile_model_with_policy(&config, &policy)
        } else {
            select_lowest_high_tier_model_with_policy(&config, &policy)
        }
    }

    /// Pick the cheapest high-tier analytical model configured for `person` (or `workspace` if configured there).
    #[must_use]
    pub fn lowest_high_tier_model_for(
        &self,
        person: [u8; 32],
        workspace: Option<WorkspaceId>,
    ) -> Option<String> {
        workspace
            .and_then(|ws| {
                self.select_tier_model_in(&self.workspace_root(&ws.to_string()), Some(ws), false)
            })
            .or_else(|| {
                self.select_tier_model_in(&self.person_settings_root(&person), workspace, false)
            })
    }

    /// Pick the strongest analytical model configured for `person` (or `workspace` if configured there).
    #[must_use]
    pub fn larger_profile_model_for(
        &self,
        person: [u8; 32],
        workspace: Option<WorkspaceId>,
    ) -> Option<String> {
        workspace
            .and_then(|ws| {
                self.select_tier_model_in(&self.workspace_root(&ws.to_string()), Some(ws), true)
            })
            .or_else(|| {
                self.select_tier_model_in(&self.person_settings_root(&person), workspace, true)
            })
    }

    /// Check whether `named` (`provider/model`) matches an enabled model configured for `person`.
    pub fn person_links_model(&self, person: &[u8; 32], named: &str) -> Result<(), String> {
        let root = self.person_settings_root(person);
        let linked: Vec<String> = if root.is_dir() {
            let config = provider_config(&root);
            if named_selection(&config, named).is_some() {
                return Ok(());
            }
            config
                .profiles
                .iter()
                .filter(|p| p.enabled)
                .map(|p| {
                    let offered: Vec<&str> = p.models.iter().map(|m| m.id.as_str()).collect();
                    format!("{} ({})", p.display_label(), offered.join(", "))
                })
                .collect()
        } else {
            Vec::new()
        };
        Err(if linked.is_empty() {
            format!(
                "{named:?} names no model: the person linked no provider on this server. Leave the model out."
            )
        } else {
            format!(
                "{named:?} names no model the person linked on this server. Name one as provider/model from: {}.",
                linked.join("; ")
            )
        })
    }

    /// Let this host's people name providers at addresses off the public
    /// internet (a model server on the operator's own network): the choice
    /// of whoever runs the host, since a call to such an address is made
    /// from inside the host's network. Off unless set.
    pub fn call_private_model_addresses(&self, allowed: bool) {
        self.inner
            .models
            .private_addresses
            .store(allowed, Ordering::Release);
    }

    /// Say this service runs on a person's own computer: the model its Agent models pane chose
    /// is linked into the workspaces it keeps ([`crate::this_computer`]).
    pub fn on_a_computer(&self) {
        self.inner
            .models
            .on_a_computer
            .store(true, Ordering::Release);
    }

    /// Answer people's model calls through `provider` in place of the
    /// host's own, so a test scripts what a provider says.
    #[cfg(any(test, feature = "test-support"))]
    pub fn answer_models_with(&self, provider: Arc<dyn ModelProvider>) {
        *self.inner.models.provider.write_recover() = provider;
    }

    /// Share `records`, the device's record of the invocations it was asked for, with this
    /// host: what a model call it answers writes what it cost into, on the record of the
    /// invocation that made the call
    /// ([`Invocations::note_spend`](tilo_invocations::Invocations::note_spend)).
    pub fn serve_invocations(&self, records: Arc<tilo_invocations::Invocations>) {
        let _ = self.inner.invocations.set(records);
    }

    /// One turn of `profile`'s model with `request`, asked here as the device that runs it
    /// ([`crate::device_models`]): no key, at whatever address the device serves it on, which
    /// is its own. Dropping the answer stops the call.
    pub async fn answer_on_device(
        &self,
        profile: &ProviderProfile,
        model: &ModelDescriptor,
        request: &ModelRequest,
        deadline: Instant,
        events: Events<'_>,
    ) -> Result<ModelResponse, ModelError> {
        let provider = Arc::clone(&*self.inner.models.provider.read_recover());
        let call = ProviderCall {
            profile,
            model,
            request,
            json_object: false,
            protected: false,
            deadline,
            // The address is the device's own: a model on its own machine or its network.
            private_addresses: true,
            quiet: None,
            key: None,
        };
        provider.answer(call, events).await
    }
}

/// One kind of one person's work, answered by the model they chose for it.
#[derive(Clone)]
pub struct ModelAnswerer {
    models: Arc<Models>,
    /// The workspaces this host keeps, whose vault the key is read from at each call.
    workspaces: crate::WeakPersonServices,
    /// The workspace's store on this host.
    root: PathBuf,
    /// The host's workspace data root (where destination policies live).
    workspace_dir: PathBuf,
    /// The key this work last took from the workspace's vault (`model_answers/kept.rs`).
    kept: Arc<kept::Key>,
    kind: Interaction,
    /// The model its caller names in place of the person's choice for the
    /// kind, as provider/model ([`Self::naming`]).
    named: Option<String>,
    /// A reviewed call may use only this exact provider configuration.
    reviewed: Option<blake3::Hash>,
    /// The workspace the work is in, when its caller said.
    workspace: Option<WorkspaceId>,
    /// Whose days the calls spend, and how much the workspace has already
    /// recorded on each day.
    spenders: Vec<(Spender, u64)>,
    /// One allowance shared across this turn's calls and inline work.
    turn_budget: Option<TurnBudget>,
    /// Explicit per-call spend reservation estimate, in micros.
    reserve_micros: Option<u64>,
    json_object: bool,
    /// How long a provider may show nothing on this model's calls, and
    /// whether one of them timed out already ([`Self::letting_go`]).
    quiet: Option<(Quiet, Arc<AtomicBool>)>,
    scheduled: Option<crate::person_device_context::ReviewDispatch>,
    analysis: Option<Arc<AnalysisDispatch>>,
}

// All copies share a single handoff. There is no retry path, even after
// local cancellation during the durable transition.
struct AnalysisDispatch {
    input: AnalysisInput,
    stage: u8,
    taken: AtomicBool,
    refused: std::sync::OnceLock<AnalysisHold>,
}

impl std::fmt::Debug for ModelAnswerer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelAnswerer")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl ModelAnswerer {
    /// Bind this reviewed model to one already claimed private analysis.
    #[must_use]
    pub fn for_analysis_once(mut self, input: &AnalysisInput, stage: u8) -> Self {
        self.analysis = Some(Arc::new(AnalysisDispatch {
            input: input.clone(),
            stage,
            taken: AtomicBool::new(false),
            refused: std::sync::OnceLock::new(),
        }));
        self
    }

    /// Only a local decision can supply a reason. Provider diagnostics
    /// may echo input and are never used for this status.
    #[must_use]
    pub fn analysis_refusal(&self) -> Option<AnalysisHold> {
        self.analysis.as_ref()?.refused.get().copied()
    }

    fn analysis_budget_refused(&self) {
        if let Some(call) = &self.analysis {
            call.refused.get_or_init(|| AnalysisHold::Budget);
        }
    }

    async fn begin_analysis(
        &self,
        call: &AnalysisDispatch,
        deadline: Instant,
    ) -> Result<(), AnalysisHold> {
        let input = &call.input;
        if self.reviewed.is_none()
            || self.scheduled.is_some()
            || self.workspace.as_ref().map(ToString::to_string).as_deref()
                != Some(input.workspace.as_str())
            || !matches!(self.spenders.as_slice(), [(payer, _)] if payer.workspace == input.workspace && payer.agent == input.scope.assistant
                && payer.limit_micros == input.scope.day_limit_micros.micros())
        {
            return Err(AnalysisHold::Changed);
        }
        if deadline <= tilo_clock::now() {
            return Err(AnalysisHold::Expired);
        }
        if call.taken.swap(true, Ordering::AcqRel) {
            return Err(AnalysisHold::AlreadyAttempted);
        }
        let services = self.workspaces.upgrade().ok_or(AnalysisHold::Unavailable)?;
        services.begin_learning_stage(input, call.stage).await?;
        if input.lease.as_ref().is_some_and(|lease| !lease.is_live()) {
            return Err(AnalysisHold::Changed);
        }
        if deadline <= tilo_clock::now()
            || i64::try_from(tilo_clock::unix_now_ms()).unwrap_or(i64::MAX) >= input.expires_at_ms
        {
            return Err(AnalysisHold::Expired);
        }
        Ok(())
    }

    /// Share the first dispatch of one device context review across its
    /// model stages. A local refusal must leave that opportunity unused.
    #[must_use]
    pub fn for_scheduled_review(
        mut self,
        review: Option<crate::person_device_context::ReviewDispatch>,
    ) -> Self {
        self.scheduled = review;
        self
    }

    /// Call only after all local checks, immediately before handing work to
    /// a provider. A refusal returns through the existing reservation guard.
    async fn begin_scheduled_review(&self, deadline: Instant) -> Result<(), ModelRefusal> {
        if let Some(call) = &self.analysis {
            return self.begin_analysis(call, deadline).await.map_err(|reason| {
                call.refused.get_or_init(|| reason);
                ModelRefusal::Provider(ModelError::new(ErrorKind::Cancelled))
            });
        }
        let Some(review) = &self.scheduled else {
            return Ok(());
        };
        if deadline <= tilo_clock::now() {
            return Err(ModelRefusal::Provider(ModelError::new(ErrorKind::TimedOut)));
        }
        let services = self
            .workspaces
            .upgrade()
            .ok_or(ModelRefusal::SettingsUnreadable)?;
        let workspace = self.workspace.as_ref().map(ToString::to_string);
        match review
            .start(&services, workspace.as_deref(), deadline)
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(ModelRefusal::Provider(ModelError::new(
                ErrorKind::Cancelled,
            ))),
            Err(error) => {
                tracing::warn!(%error, "could not save the scheduled review before dispatch");
                Err(ModelRefusal::SettingsUnreadable)
            }
        }
    }

    /// Ask for a JSON object on providers with that output mode. The caller
    /// still validates the contents before it acts on them.
    #[must_use]
    pub fn json_object(mut self, enabled: bool) -> Self {
        self.json_object = enabled;
        self
    }

    /// The kind of work this answers.
    #[must_use]
    pub const fn kind(&self) -> Interaction {
        self.kind
    }

    /// This model, asked with the model `named` names in place of the
    /// person's choice for the kind: `provider/model`, the provider by its id
    /// in the person's settings on this server or by the name they gave it,
    /// whatever the case. It answers only where those settings hold that
    /// provider, switched on, and it offers that model, so the person's own
    /// key pays either way. A name that names nothing here changes nothing
    /// and the choice for the kind answers as before: an agent's model chosen
    /// on a member's device names a provider of that device's settings,
    /// which this server may not hold.
    #[must_use]
    pub fn naming(mut self, named: Option<&str>) -> Self {
        self.named = named
            .map(str::trim)
            .filter(|named| !named.is_empty())
            .map(str::to_owned);
        self
    }

    /// This model, asked for work in `workspace`: where what a request
    /// carries comes from. A workspace's rule on where its content may be
    /// sent is held against the provider here, so every caller that works
    /// in a workspace says which.
    #[must_use]
    pub fn working_in(mut self, workspace: WorkspaceId) -> Self {
        self.workspace = Some(workspace);
        self
    }

    /// This model, asked for `spender`: an agent whose workspace bounds what
    /// it may spend in a day. Every answer's cost is counted on that day,
    /// also when many calls run at once, and a call that starts once the
    /// limit is reached is refused before the provider is asked.
    ///
    /// Said more than once, a call spends every day it was given: the
    /// agent's, and that of a piece of its work its person bounded on its
    /// own (an event, a task). Each counts the answer, the first limit
    /// reached refuses the call, and [`Answer::spent_today_micros`] stays
    /// the first day's.
    #[must_use]
    pub fn spending_as(self, spender: Spender) -> Self {
        self.spending_after(spender, 0)
    }

    /// Like [`Self::spending_as`], with a day total already observed in the
    /// workspace. The host counts the higher total when the two differ.
    #[must_use]
    pub fn spending_after(mut self, spender: Spender, spent_micros: u64) -> Self {
        self.spenders.push((spender, spent_micros));
        self
    }

    /// Count every call against the running turn's allowance as well as its
    /// spenders' days. Cloning the model keeps the same allowance.
    #[must_use]
    pub fn within_budget(mut self, budget: Option<TurnBudget>) -> Self {
        self.turn_budget = budget;
        self
    }

    /// Reserve at least `micros` while a call is in flight. An explicit
    /// reservation cannot reduce the amount required by the model's price.
    #[must_use]
    pub const fn reserving(mut self, micros: u64) -> Self {
        self.reserve_micros = Some(micros);
        self
    }

    /// Provider settings may come from a person's profile. Calls on behalf
    /// of the same workspace still share one balance and in-flight holds.
    fn spending_root(&self) -> PathBuf {
        self.workspace.map_or_else(
            || self.root.clone(),
            |workspace| {
                tilo_workspace_service::workspaces::workspace_stores::workspace_store_dir(
                    &self.workspace_dir,
                    &workspace.to_string(),
                )
            },
        )
    }

    fn reserve(&self, estimate: Option<u64>) -> Result<spend::Reservation, ModelRefusal> {
        self.models
            .spend
            .reserve(
                self.spending_root(),
                self.spenders.clone(),
                estimate.max(self.reserve_micros),
                self.turn_budget.as_ref(),
                self.analysis.is_some(),
            )
            .map_err(ModelRefusal::from)
    }

    /// The same model, its calls letting go of a provider that shows
    /// nothing for as long as `quiet` says. Such a call ends as timed out,
    /// for its caller to ask anew, and from then on this model's calls wait
    /// the longer of the two times.
    #[must_use]
    pub fn letting_go(mut self, quiet: Quiet) -> Self {
        self.quiet = Some((quiet, Arc::default()));
        self
    }

    /// What `spender` has spent on its day so far, in millionths of the
    /// currency, as this person's store counts it: nothing on a day not
    /// counted yet.
    #[must_use]
    pub fn spent_by(&self, spender: &Spender) -> u64 {
        self.models.spend.spent(&self.spending_root(), spender)
    }

    /// What `spender` has spent today, returning an error if the spend log is unreadable.
    pub fn try_spent_by(&self, spender: &Spender) -> Result<u64, SpendError> {
        self.models.spend.try_spent(&self.spending_root(), spender)
    }

    /// What `spender` currently has reserved by in-flight model calls today.
    #[must_use]
    pub fn reserved_by(&self, spender: &Spender) -> u64 {
        self.models.spend.reserved(&self.spending_root(), spender)
    }

    /// How many unpriced/unknown-cost calls `spender` made today.
    pub fn unknown_calls_by(&self, spender: &Spender) -> Result<u64, SpendError> {
        self.models
            .spend
            .unknown_calls(&self.spending_root(), spender)
    }

    /// What would answer now, or why nothing can. It reads the workspace's
    /// settings from disk, so an asynchronous caller asks it off the
    /// runtime's workers; whether a key is kept is what the settings name.
    pub fn linked(&self) -> Result<Linked, ModelRefusal> {
        self.resolve().map(|resolved| resolved.linked())
    }

    /// The selection and the same upload-specific ceiling applied at dispatch.
    /// A profile needs both to budget its generated handoffs before sending.
    ///
    /// # Errors
    /// As for [`Self::linked`].
    pub fn linked_for_upload(&self) -> Result<UploadRoute, ModelRefusal> {
        let resolved = self.resolve()?;
        let dispatch = self.scheduled.as_ref();
        Ok(UploadRoute {
            linked: resolved.linked(),
            output_limit: resolved.upload_limit(dispatch),
            profile_limits: dispatch
                .filter(|d| d.profile_review() == Some(true))
                .and_then(|_| resolved.profile_limits()),
        })
    }

    /// Ask the person's model `request`, handing what streams to `events` as
    /// it arrives, until `deadline`. Dropping the answer on its way stops
    /// the call.
    #[allow(
        clippy::too_many_lines,
        reason = "end-to-end model invocation, fallback, and spend reconciliation"
    )]
    pub async fn answer(
        &self,
        request: &ModelRequest,
        deadline: Instant,
        events: Events<'_>,
    ) -> Result<Answer, ModelRefusal> {
        self.within_day()
            .inspect_err(|_| self.analysis_budget_refused())?;
        // The settings and the vault are files: read off the runtime's
        // workers, which serve every other member meanwhile.
        let reading = self.clone();
        let resolved = tokio::task::spawn_blocking(move || reading.resolve())
            .await
            .map_err(|error| {
                tracing::warn!(%error, "a person's model settings were not read");
                ModelRefusal::SettingsUnreadable
            })??;
        let mut resolved = resolved;
        resolved.takes(request)?;
        let bounded = resolved.bounded_upload(self.scheduled.as_ref(), request);
        let request = bounded.as_ref().unwrap_or(request);
        let output_cap = agent_provider_config::wire::output_cap(
            &resolved.profile,
            &resolved.model.id,
            request.max_output_tokens,
        )
        .map_err(ModelRefusal::Provider)?;
        let estimate = estimate_call_cost_micros(&resolved.model.id, request, output_cap);
        if let Some(call) = &self.analysis
            && estimate.is_none()
        {
            call.refused.get_or_init(|| AnalysisHold::Budget);
            return Err(ModelRefusal::SpendUnreadable);
        }
        let reservation = self
            .reserve(estimate)
            .inspect_err(|_| self.analysis_budget_refused())?;
        let workspaces = self
            .workspaces
            .upgrade()
            .ok_or(ModelRefusal::SettingsUnreadable)?;
        // A model one of the person's devices runs is asked of that device, over its own
        // connection: the host holds no address of it, and never calls one.
        if resolved.profile.device.is_some() {
            let workspace = self
                .workspace
                .as_ref()
                .map(ToString::to_string)
                .ok_or(ModelRefusal::SettingsUnreadable)?;
            return self
                .answer_on_serving_device(
                    &resolved,
                    &workspace,
                    request,
                    deadline,
                    events,
                    reservation,
                )
                .await;
        }
        let signed_in = resolved.profile.sign_in.is_some();
        if let Some(workspace) = self.workspace.as_ref().map(ToString::to_string) {
            // The work's own model calls are this host's, for the work's agent.
            let keys = ProviderKeys::of(workspaces.vault_at(&workspace), "");
            if signed_in {
                resolved.key = Some(
                    self.models
                        .fresh_access((keys, &self.root), &resolved.profile, false)
                        .await?,
                );
            } else {
                resolved.key = self.kept.of(keys, &resolved.profile).await?;
                // Only a server on the operator's own network may take no key.
                if resolved.key.is_none() && self.provider().reaches(&resolved.profile.endpoint) {
                    return Err(ModelRefusal::NoKey {
                        provider: resolved.profile.display_label().to_owned(),
                    });
                }
            }
        } else {
            if signed_in {
                return Err(ModelRefusal::NoKey {
                    provider: resolved.profile.display_label().to_owned(),
                });
            }
            resolved.key = None;
            if self.provider().reaches(&resolved.profile.endpoint) {
                return Err(ModelRefusal::NoKey {
                    provider: resolved.profile.display_label().to_owned(),
                });
            }
        }
        let provider = self.provider();
        self.begin_scheduled_review(deadline).await?;
        let mut answered = self
            .ask_provider(&*provider, &resolved, request, deadline, &mut *events)
            .await;
        // An access token the backend turned away is refreshed once and
        // asked with again: it may have been revoked before it ran out.
        if signed_in
            && self
                .scheduled
                .as_ref()
                .is_none_or(crate::person_device_context::ReviewDispatch::scheduled)
            && self.reviewed.is_none()
            && let Some(workspace) = self.workspace.as_ref().map(ToString::to_string)
            && let Err(error) = &answered
            && error.kind == ErrorKind::Authentication
        {
            let keys = ProviderKeys::of(workspaces.vault_at(&workspace), "");
            resolved.key = Some(
                self.models
                    .fresh_access((keys, &self.root), &resolved.profile, true)
                    .await?,
            );
            // The source may have been withdrawn while access was refreshed.
            self.begin_scheduled_review(deadline).await?;
            answered = self
                .ask_provider(&*provider, &resolved, request, deadline, events)
                .await;
        }
        let response = match answered {
            Ok(response) => response,
            Err(error) => {
                reservation.release();
                if error.kind == ErrorKind::TimedOut {
                    tracing::warn!(
                        model = %resolved.model.id,
                        "a model call timed out with uncertain provider cost; reservation released"
                    );
                }
                return Err(ModelRefusal::of_provider(
                    resolved.profile.display_label(),
                    error,
                ));
            }
        };
        let cost = answer_cost(&resolved.model.id, &response);
        if cost.is_unknown() {
            tracing::warn!(
                model = %resolved.model.id,
                input_tokens = response.usage.input_tokens,
                output_tokens = response.usage.output_tokens,
                "model pricing is unknown; call cost is not zero"
            );
        }
        let spent_today_micros = reservation.reconcile(response.cost_micros, cost.is_unknown());
        Ok(Answer {
            response,
            linked: resolved.linked(),
            spent_today_micros,
            cost,
        })
    }

    /// Ask Gemini Decision 1 a single yes/no question, returning `Ok(None)` when unavailable.
    pub async fn decide_yes_no_with_gemini(
        &self,
        input: &str,
        instructions: &str,
        deadline: Instant,
    ) -> Result<Option<GeminiDecision>, ModelRefusal> {
        let Some(mut all) = self
            .decide_questions_with_gemini(input, &[("decide", instructions)], deadline)
            .await?
        else {
            return Ok(None);
        };
        Ok(all.answers.remove("decide"))
    }

    /// Ask Gemini Decision 1 a batch of yes/no questions, returning `Ok(None)` when unavailable.
    pub async fn decide_questions_with_gemini(
        &self,
        input: &str,
        questions: &[(&str, &str)],
        deadline: Instant,
    ) -> Result<Option<GeminiDecisions>, ModelRefusal> {
        self.decisions_using(input, questions, deadline, |wire, ask| async move {
            wire.send(ask).await
        })
        .await
    }

    async fn decisions_using<F>(
        &self,
        input: &str,
        questions: &[(&str, &str)],
        deadline: Instant,
        transport: impl FnOnce(crate::connections::wire::Wire, crate::connections::wire::Ask) -> F,
    ) -> Result<Option<GeminiDecisions>, ModelRefusal>
    where
        F: Future<
            Output = Result<crate::connections::wire::Sent, crate::connections::wire::Problem>,
        >,
    {
        if questions.is_empty() {
            return Ok(None);
        }
        self.within_day()?;
        let reading = self.clone();
        let Some((profile, key)) = self.resolve_gemini_decision_async(reading).await? else {
            return Ok(None);
        };
        let q_bytes: usize = questions
            .iter()
            .map(|(k, v)| k.len().saturating_add(v.len()))
            .sum();
        let est_tokens = u64::try_from(input.len().saturating_add(q_bytes))
            .unwrap_or(u64::MAX)
            .div_ceil(4)
            .max(1);
        let reservation = self.reserve(Some(est_tokens.div_ceil(10).max(1)))?;
        let remaining = deadline.saturating_duration_since(tilo_clock::now());
        let reach = crate::connections::wire::Reach::of(self.models.private_addresses());
        let q_map: serde_json::Map<String, serde_json::Value> = questions
            .iter()
            .map(|(id, instr)| {
                (
                    (*id).to_owned(),
                    serde_json::json!({ "type": "noul", "instructions": instr }),
                )
            })
            .collect();
        let body = serde_json::to_vec(&serde_json::json!({
            "model": GEMINI_DECISION_MODEL,
            "input": input,
            "questions": q_map
        }));
        let (Ok(body), Ok(wire), Ok(url), Ok(api_key)) = (
            body,
            crate::connections::wire::Wire::new(&reach),
            tilo_net::Url::parse(GEMINI_DECISIONS_URL),
            tilo_net::HeaderValue::from_str(key.as_str()),
        ) else {
            reservation.release();
            return Ok(None);
        };
        if remaining.is_zero() {
            reservation.release();
            return Ok(None);
        }
        let ask = crate::connections::wire::Ask {
            url,
            post: Some(body),
            wait: remaining,
            most: 64 * 1024,
            whole: None,
            headers: vec![
                (
                    "content-type",
                    tilo_net::HeaderValue::from_static("application/json"),
                ),
                ("x-goog-api-key", api_key),
            ],
        };
        self.begin_scheduled_review(deadline).await?;
        let Ok(sent) = transport(wire, ask).await else {
            reservation.release();
            tracing::debug!(
                provider = profile.display_label(),
                "gemini-decision-1 unavailable; falling back"
            );
            return Ok(None);
        };
        if !(200..300).contains(&sent.status) {
            reservation.release();
            return Ok(None);
        }
        let Some(parsed) = parse_gemini_decisions_answer(&sent.body) else {
            reservation.release();
            tracing::warn!(
                provider = profile.display_label(),
                "gemini-decision-1 returned unreadable payload"
            );
            return Ok(None);
        };
        let _ = reservation.reconcile(parsed.input_tokens.max(est_tokens).div_ceil(10), false);
        Ok(Some(parsed))
    }

    async fn resolve_gemini_decision_async(
        &self,
        reading: Self,
    ) -> Result<Option<(ProviderProfile, zeroize::Zeroizing<String>)>, ModelRefusal> {
        let profile = tokio::task::spawn_blocking(move || reading.resolve_gemini_profile())
            .await
            .map_err(|error| {
                tracing::warn!(%error, "could not inspect person model settings for gemini-decision-1");
                ModelRefusal::SettingsUnreadable
            })??;
        let Some(profile) = profile else {
            return Ok(None);
        };
        let key = if let Some(workspace) = self.workspace.as_ref().map(ToString::to_string) {
            let workspaces = self
                .workspaces
                .upgrade()
                .ok_or(ModelRefusal::SettingsUnreadable)?;
            let keys = ProviderKeys::of(workspaces.vault_at(&workspace), "");
            self.kept.of(keys, &profile).await?
        } else {
            None
        };
        Ok(key.map(|k| (profile, k)))
    }

    fn resolve_gemini_profile(&self) -> Result<Option<ProviderProfile>, ModelRefusal> {
        if !self.root.is_dir() {
            return Ok(None);
        }
        let config = provider_config(&self.root);
        let Some(profile) = select_gemini_decision_profile(&config) else {
            return Ok(None);
        };
        let workspace = self.workspace.as_ref().map(|id| WorkspaceCheck {
            id,
            dir: &self.workspace_dir,
            store: &self.models.destinations,
        });
        let (private, provider) = (self.models.private_addresses(), self.provider());
        may_send(workspace, &config, profile, |c| {
            private || provider.reaches(&c.endpoint)
        })?;
        Ok(Some(profile.clone()))
    }

    /// One turn of `resolved`'s model, asked of the device that serves it
    /// ([`crate::device_models`]) over that device's own connection, and followed as the model
    /// writes it. Dropping the answer stops the call there.
    #[expect(
        clippy::too_many_lines,
        reason = "one call's whole way to the device: its ask, its stream and every way it ends"
    )]
    async fn answer_on_serving_device(
        &self,
        resolved: &Resolved,
        workspace: &str,
        request: &ModelRequest,
        deadline: Instant,
        events: Events<'_>,
        reservation: spend::Reservation,
    ) -> Result<Answer, ModelRefusal> {
        let named = resolved
            .profile
            .device
            .as_deref()
            .ok_or(ModelRefusal::SettingsUnreadable)?;
        let key = hex::decode(named).map_err(|error| {
            tracing::warn!(%error, "a model's device names no key");
            ModelRefusal::SettingsUnreadable
        })?;
        let device: [u8; 32] = key.as_slice().try_into().map_err(|_| {
            tracing::warn!(device = named, "a model's device key is not a device's");
            ModelRefusal::SettingsUnreadable
        })?;
        // Only a model this device itself runs is asked here: a loopback address on it. A host
        // never makes a device call another address, whatever a workspace's member wrote.
        if EndpointLocation::of_endpoint(&resolved.profile.endpoint)
            != Some(EndpointLocation::ThisDevice)
        {
            return Err(ModelRefusal::Provider(ModelError::new(
                ErrorKind::InvalidRequest,
            )));
        }
        let label = resolved
            .profile
            .device_label
            .clone()
            .unwrap_or_else(|| hex::encode(device));
        let workspaces = self
            .workspaces
            .upgrade()
            .ok_or(ModelRefusal::SettingsUnreadable)?;
        let Some(remote) = workspaces.providers().device(workspace, device) else {
            return Err(ModelRefusal::DeviceOffline { device: label });
        };
        let remote = Arc::new(remote) as Arc<dyn ActionProvider + Send + Sync>;
        let cert = workspaces.device_cert();
        let caller = Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace.to_owned());
        let asked = crate::device_models::Ask {
            workspace: workspace.to_owned(),
            profile: resolved.profile.clone(),
            model: resolved.model.clone(),
            request: request.clone(),
        };
        let serde_json::Value::Object(arguments) =
            serde_json::to_value(&asked).map_err(|_| ModelRefusal::SettingsUnreadable)?
        else {
            return Err(ModelRefusal::SettingsUnreadable);
        };
        let asked = InvokeRequest::plain(crate::device_models::target(), arguments);
        let invocation = asked.invocation;
        self.begin_scheduled_review(deadline).await?;
        let mut cancels = CancelsOnDrop {
            remote: Some(remote.clone()),
            caller: caller.clone(),
            invocation,
            armed: true,
            runtime: tokio::runtime::Handle::current(),
        };
        let mut status = match remote.invoke(&caller, asked).await {
            Some(Ok(receipt)) => receipt.status,
            Some(Err(ActionCallError::NotPermitted)) => {
                cancels.armed = false;
                return Err(ModelRefusal::Provider(ModelError {
                    kind: ErrorKind::PermissionDenied,
                    message: "the workspace does not let this device's model answer here"
                        .to_owned(),
                }));
            }
            Some(Err(error)) => {
                cancels.armed = false;
                let mut unreachable = ModelError::new(ErrorKind::Unavailable);
                unreachable.message = format!("{error:?}");
                return Err(ModelRefusal::Provider(unreachable));
            }
            None => {
                cancels.armed = false;
                return Err(ModelRefusal::DeviceOffline { device: label });
            }
        };
        let mut seen = UpdateMark::Accepted;
        let until = tokio::time::Instant::from_std(deadline);
        loop {
            match status {
                ReceiptStatus::Accepted => {}
                ReceiptStatus::Completed { output } => {
                    let response = output
                        .value
                        .and_then(|value| serde_json::from_value::<ModelResponse>(value).ok())
                        .ok_or_else(|| {
                            ModelRefusal::Provider(ModelError::new(ErrorKind::InvalidResponse))
                        })?;
                    cancels.armed = false;
                    let cost = answer_cost(&resolved.model.id, &response);
                    let spent_today_micros =
                        reservation.reconcile(response.cost_micros, cost.is_unknown());
                    return Ok(Answer {
                        response,
                        linked: resolved.linked(),
                        spent_today_micros,
                        cost,
                    });
                }
                ReceiptStatus::Failed { error: failure } => {
                    cancels.armed = false;
                    let error = failure
                        .details
                        .and_then(|details| {
                            tilo_failure::ignored!(
                                "a device's failure details are unreadable; its words stand instead",
                                serde_json::from_value::<ModelError>(details).ok()
                            )
                        })
                        .unwrap_or_else(|| {
                            let mut error = ModelError::new(ErrorKind::Unavailable);
                            error.message.clone_from(&failure.message);
                            error
                        });
                    return Err(ModelRefusal::Provider(error));
                }
                ReceiptStatus::Rejected { error } => {
                    cancels.armed = false;
                    let mut refused = ModelError::new(ErrorKind::PermissionDenied);
                    refused.message = error.to_string();
                    return Err(ModelRefusal::Provider(refused));
                }
                ReceiptStatus::Cancelled { .. } => {
                    cancels.armed = false;
                    return Err(ModelRefusal::Provider(ModelError::new(
                        ErrorKind::Cancelled,
                    )));
                }
            }
            // Wait for the call to move before looking, so the look yields to the device's own
            // work and reads the newest state it has.
            if let Some(change) = remote.next_change(&caller, &invocation) {
                if tokio::time::timeout_at(until, change).await.is_err() {
                    return Err(ModelRefusal::Provider(ModelError::new(ErrorKind::TimedOut)));
                }
            } else if tokio::time::Instant::now() >= until {
                return Err(ModelRefusal::Provider(ModelError::new(ErrorKind::TimedOut)));
            } else {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            if let Some(state) = remote.observe(&caller, &invocation)
                && UpdateMark::of(&state.update) != seen
            {
                seen = UpdateMark::of(&state.update);
                if let InvocationUpdate::Item { value, .. } = &state.update
                    && let Ok(piece) =
                        serde_json::from_value::<crate::device_models::Piece>(value.clone())
                {
                    tell(piece, events);
                }
                status = state.receipt().status;
            }
        }
    }

    /// One call of `resolved`'s provider, held to `deadline`.
    async fn ask_provider(
        &self,
        provider: &dyn ModelProvider,
        resolved: &Resolved,
        request: &ModelRequest,
        deadline: Instant,
        events: Events<'_>,
    ) -> Result<ModelResponse, ModelError> {
        let call = ProviderCall {
            profile: &resolved.profile,
            model: &resolved.model,
            request,
            json_object: self.json_object && request.tools.is_empty(),
            protected: self.reviewed.is_some()
                || self
                    .scheduled
                    .as_ref()
                    .is_some_and(|review| !review.scheduled()),
            deadline,
            private_addresses: self.models.private_addresses.load(Ordering::Acquire),
            quiet: self.quiet_now(),
            key: resolved.key.as_deref().map(String::as_str),
        };
        tokio::time::timeout_at(
            tokio::time::Instant::from_std(deadline),
            self.noting_time_outs(provider.answer(call, events)),
        )
        .await
        .unwrap_or_else(|_| Err(ModelError::new(ErrorKind::TimedOut)))
    }

    /// How long the provider may show nothing on a call made now.
    fn quiet_now(&self) -> Option<Duration> {
        self.quiet.as_ref().map(|(quiet, timed_out)| {
            if timed_out.load(Ordering::Acquire) {
                quiet.after_silence
            } else {
                quiet.first
            }
        })
    }

    /// `answer` as it comes, noting a call that timed out: the model's next
    /// calls wait the longer time ([`Quiet::after_silence`]).
    async fn noting_time_outs(
        &self,
        answer: ProviderFuture<'_>,
    ) -> Result<ModelResponse, ModelError> {
        let answer = answer.await;
        if let (Err(error), Some((_, timed_out))) = (&answer, &self.quiet)
            && error.kind == ErrorKind::TimedOut
        {
            timed_out.store(true, Ordering::Release);
        }
        answer
    }

    /// Price the assembled text and output allowance for each protected
    /// request. Dispatch still reserves each actual request atomically.
    pub fn check_analysis_reserve(&self, calls: &[(u64, u32)]) -> Result<(), AnalysisHold> {
        let [(payer, prior)] = self.spenders.as_slice() else {
            return Err(AnalysisHold::Budget);
        };
        if self.reviewed.is_none() || self.turn_budget.is_some() {
            return Err(AnalysisHold::Unavailable);
        }
        if calls.len()
            != usize::from(tilo_actions::remote::person_device_context::ANALYSIS_MAX_CALLS)
        {
            return Err(AnalysisHold::Incomplete);
        }
        let resolved = self.resolve().map_err(|_| AnalysisHold::Changed)?;
        let estimate = calls.iter().try_fold(0_u64, |total, &(bytes, requested)| {
            let cap = agent_provider_config::wire::output_cap(
                &resolved.profile,
                &resolved.model.id,
                requested,
            )
            .map_err(|_| AnalysisHold::Incomplete)?;
            let cost = estimate_cost_micros(&resolved.model.id, bytes, 0, cap)
                .ok_or(AnalysisHold::Budget)?;
            total.checked_add(cost).ok_or(AnalysisHold::Budget)
        })?;
        self.models
            .spend
            .check_analysis_reserve(&self.spending_root(), payer, *prior, estimate)
            .map_err(|_| AnalysisHold::Budget)
    }

    /// Refuses a call for an agent, or a piece of its work, that has used
    /// its day: the first of the days the call spends whose limit is
    /// reached.
    pub fn within_day(&self) -> Result<(), ModelRefusal> {
        self.models
            .spend
            .check_available(&self.spending_root(), &self.spenders)
            .map_err(ModelRefusal::from)
    }

    /// [`Self::answer`] for a caller on a thread of its own, which waits
    /// here until the answer, `deadline`, or `stopped` says the call was let
    /// go of (the person cancelled, a newer message replaced the turn).
    /// Never called from an asynchronous task: that one awaits
    /// [`Self::answer`] and drops it to stop.
    pub fn answer_blocking(
        &self,
        request: &ModelRequest,
        deadline: Instant,
        stopped: &(dyn Fn() -> bool + Sync),
        events: Events<'_>,
    ) -> Result<Answer, ModelRefusal> {
        let Some(runtime) = self.models.runtime.as_ref() else {
            return Err(ModelRefusal::Provider(ModelError::new(
                ErrorKind::Unavailable,
            )));
        };
        runtime.block_on(async {
            tokio::select! {
                answer = self.answer(request, deadline, events) => answer,
                () = until(stopped) => {
                    Err(ModelRefusal::Provider(ModelError::new(ErrorKind::Cancelled)))
                }
            }
        })
    }

    /// One answer in words to `instructions` about `input`, with no tools:
    /// a judgment, a label, a summary. For a caller on a thread of its own,
    /// as [`Self::answer_blocking`] is.
    pub fn say_blocking(
        &self,
        (instructions, input): (&str, &str),
        max_output_tokens: u32,
        deadline: Instant,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<Answer, ModelRefusal> {
        let request = ModelRequest {
            messages: vec![
                Message::text(Role::System, instructions),
                Message::text(Role::User, input),
            ],
            tools: Vec::new(),
            tool_choice: ToolChoice::None,
            max_output_tokens,
        };
        self.answer_blocking(&request, deadline, stopped, &mut |_| {})
    }

    fn provider(&self) -> Arc<dyn ModelProvider> {
        Arc::clone(&*self.models.provider.read_recover())
    }

    fn resolve(&self) -> Result<Resolved, ModelRefusal> {
        let resolved = self.read_choice(self.reviewed.is_some())?;
        if let Some(reviewed) = self.reviewed
            && resolved.review(self.kind)?.binding != reviewed
        {
            return Err(ModelRefusal::ChoiceUnusable {
                kind: self.kind,
                provider: resolved.profile.display_label().to_owned(),
                model: resolved.model.id.clone(),
            });
        }
        Ok(resolved)
    }

    fn read_choice(&self, strict: bool) -> Result<Resolved, ModelRefusal> {
        let workspace = self.workspace.as_ref().map(|id| WorkspaceCheck {
            id,
            dir: &self.workspace_dir,
            store: &self.models.destinations,
        });
        resolve(
            &self.root,
            (self.kind, self.named.as_deref().map(|name| (name, strict))),
            workspace,
            self.models.private_addresses.load(Ordering::Acquire),
            &*self.provider(),
        )
    }
}

/// One piece of a model's answer, as the device that serves it sent it, told to `events`.
fn tell(piece: crate::device_models::Piece, events: Events<'_>) {
    let event = match piece {
        crate::device_models::Piece::Text { text } => StreamEvent::TextDelta { text },
        crate::device_models::Piece::Reasoning { text } => StreamEvent::ReasoningDelta { text },
        crate::device_models::Piece::Tool {
            index,
            id,
            name,
            arguments,
        } => StreamEvent::ToolCallDelta {
            index,
            id,
            name,
            arguments,
        },
    };
    events(event);
}

/// Stops the call on the device that serves it when the answer is let go of on its way.
struct CancelsOnDrop {
    remote: Option<Arc<dyn ActionProvider + Send + Sync>>,
    caller: Caller,
    invocation: InvocationId,
    armed: bool,
    runtime: tokio::runtime::Handle,
}

impl Drop for CancelsOnDrop {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (Some(remote), caller, invocation) =
            (self.remote.take(), self.caller.clone(), self.invocation)
        else {
            return;
        };
        self.runtime.spawn(async move {
            let _ = remote.cancel(&caller, &invocation).await;
        });
    }
}

/// Returns once `stopped` says the call was let go of.
async fn until(stopped: &(dyn Fn() -> bool + Sync)) {
    while !stopped() {
        tokio::time::sleep(STOP_LOOK).await;
    }
}

struct WorkspaceCheck<'a> {
    id: &'a WorkspaceId,
    dir: &'a Path,
    store: &'a destinations::Store,
}

fn may_send(
    workspace: Option<WorkspaceCheck<'_>>,
    config: &agent_provider_config::ProviderConfig,
    profile: &ProviderProfile,
    reachable: impl Fn(&ProviderProfile) -> bool,
) -> Result<(), ModelRefusal> {
    let Some(ws) = workspace else {
        return Ok(());
    };
    let policy = match ws.store.get(ws.dir, ws.id) {
        Ok(p) => p,
        Err(error) => {
            tracing::warn!(
                workspace = %ws.id,
                %error,
                "workspace data-destination policy could not be read; refusing model call"
            );
            return Err(ModelRefusal::WorkspaceRefuses {
                provider: profile.display_label().to_owned(),
                destination: destinations::sanitize_destination(&profile.endpoint),
                allowed_alternatives: Vec::new(),
            });
        }
    };
    if policy.permits(profile) {
        return Ok(());
    }
    Err(ModelRefusal::WorkspaceRefuses {
        provider: profile.display_label().to_owned(),
        destination: destinations::sanitize_destination(&profile.endpoint),
        allowed_alternatives: policy.allowed_alternatives(config, reachable),
    })
}

fn answer_cost(model_id: &str, response: &ModelResponse) -> AnswerCost {
    if response.cost_micros > 0 {
        return AnswerCost::Known(response.cost_micros);
    }
    #[cfg(feature = "agents")]
    {
        if tilo_model_gateway::pricing::price_of(model_id).is_some() {
            AnswerCost::Known(0)
        } else {
            AnswerCost::Unknown
        }
    }
    #[cfg(not(feature = "agents"))]
    {
        let _ = model_id;
        if response.usage.total_tokens > 0
            || response.usage.input_tokens > 0
            || response.usage.output_tokens > 0
        {
            AnswerCost::Unknown
        } else {
            AnswerCost::Known(0)
        }
    }
}

/// Text allowance used by ordinary model reservations and context previews.
#[must_use]
pub const fn estimated_text_tokens(bytes: u64) -> u64 {
    bytes.div_ceil(4)
}

#[cfg(feature = "agents")]
fn estimate_call_cost_micros(
    model_id: &str,
    request: &ModelRequest,
    output_cap: u32,
) -> Option<u64> {
    let (mut bytes, mut image_tokens) = (0_u64, 0_u64);
    let add = |b: &mut u64, n: usize| *b = b.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    for m in &request.messages {
        for p in &m.content {
            match p {
                Content::Text { text } | Content::Reasoning { text, .. } => {
                    add(&mut bytes, text.len());
                }
                Content::ToolCall(c) => {
                    add(&mut bytes, c.name.len());
                    add(&mut bytes, c.input.to_string().len());
                }
                Content::ToolResult(r) => add(&mut bytes, r.content.len()),
                Content::Image { .. } => image_tokens = image_tokens.saturating_add(1_000),
            }
        }
    }
    for t in &request.tools {
        add(&mut bytes, t.name.len());
        add(&mut bytes, t.description.len());
        add(&mut bytes, t.input_schema.to_string().len());
    }
    estimate_cost_micros(model_id, bytes, image_tokens, output_cap)
}

#[cfg(feature = "agents")]
fn estimate_cost_micros(
    model_id: &str,
    bytes: u64,
    image_tokens: u64,
    output_cap: u32,
) -> Option<u64> {
    tilo_model_gateway::pricing::estimated_max_cost_micros(
        model_id,
        estimated_text_tokens(bytes).saturating_add(image_tokens),
        u64::from(output_cap),
    )
}

#[cfg(not(feature = "agents"))]
fn estimate_cost_micros(_: &str, _: u64, _: u64, _: u32) -> Option<u64> {
    None
}

#[cfg(not(feature = "agents"))]
fn estimate_call_cost_micros(_: &str, _: &ModelRequest, _: u32) -> Option<u64> {
    None
}

/// One yes/no decision from Gemini Decision 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeminiDecision {
    pub yes: bool,
    pub probability: f64,
    pub confidence: f64,
    pub input_tokens: u64,
}

/// Batch of yes/no decisions from Gemini Decision 1.
#[derive(Clone, Debug, PartialEq)]
pub struct GeminiDecisions {
    pub answers: std::collections::BTreeMap<String, GeminiDecision>,
    pub input_tokens: u64,
}

fn is_google_gemini_profile(p: &ProviderProfile) -> bool {
    p.enabled
        && p.sign_in.is_none()
        && p.endpoint
            .to_ascii_lowercase()
            .contains("generativelanguage.googleapis.com")
}

fn select_gemini_decision_profile(
    config: &agent_provider_config::ProviderConfig,
) -> Option<&ProviderProfile> {
    if let Some((pinned, _)) = config.interaction_selection(Interaction::Classifier) {
        return is_google_gemini_profile(pinned).then_some(pinned);
    }
    config
        .active_profile()
        .filter(|p| is_google_gemini_profile(p))
        .or_else(|| config.profiles.iter().find(|p| is_google_gemini_profile(p)))
}

pub(crate) fn parse_gemini_decisions_answer(body: &[u8]) -> Option<GeminiDecisions> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let map = value.get("answers")?.as_object()?;
    let input_tokens = value
        .pointer("/usage/total_input_tokens")
        .or_else(|| value.pointer("/usage/totalInputTokens"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let mut answers = std::collections::BTreeMap::new();
    for (key, answer) in map {
        let Some(probability) = answer.get("noul").and_then(serde_json::Value::as_f64) else {
            continue;
        };
        if !probability.is_finite() || !(0.0..=1.0).contains(&probability) {
            continue;
        }
        let confidence = answer
            .get("confidence")
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
            .unwrap_or(1.0);
        answers.insert(
            key.clone(),
            GeminiDecision {
                yes: probability >= 0.5,
                probability,
                confidence,
                input_tokens,
            },
        );
    }
    (!answers.is_empty()).then_some(GeminiDecisions {
        answers,
        input_tokens,
    })
}

#[cfg(test)]
pub(crate) fn parse_gemini_decision_answer(body: &[u8]) -> Option<GeminiDecision> {
    parse_gemini_decisions_answer(body)?
        .answers
        .remove("decide")
}

fn is_non_analytical_model(id: &str) -> bool {
    const EXCL: &[&str] = &[
        "embedding",
        "embed-",
        "tts",
        "whisper",
        "transcribe",
        "imagen",
        "veo",
        "dall-e",
        "moderation",
        "rerank",
        "realtime",
        "audio",
        "computer-use",
        "decision",
        "aqa",
        "bison",
        "gecko",
        "gemma-2b",
        "gemma-3-1b",
        "gemma-3-4b",
        "-nano",
        "flash-lite",
        "8b",
    ];
    let lower = id.to_ascii_lowercase();
    EXCL.iter().any(|n| lower.contains(n))
}

fn model_price_sum(model_id: &str) -> Option<u64> {
    #[cfg(feature = "agents")]
    {
        tilo_model_gateway::pricing::price_of(model_id).map(|p| p.input.saturating_add(p.output))
    }
    #[cfg(not(feature = "agents"))]
    {
        let _ = model_id;
        None
    }
}

fn match_tier(lower: &str, tiers: &[&[&str]]) -> u8 {
    for (idx, needles) in tiers.iter().enumerate() {
        if needles.iter().any(|n| lower.contains(n)) {
            return u8::try_from(idx).unwrap_or(u8::MAX);
        }
    }
    u8::try_from(tiers.len()).unwrap_or(u8::MAX)
}

fn lowest_high_tier_rank(model: &ModelDescriptor) -> (u8, u64, String) {
    let lower = model.id.to_ascii_lowercase();
    let tier = match_tier(
        &lower,
        &[
            &["gemini-4-hydrogen", "claude-sonnet-5", "gpt-5-mini"],
            &[
                "gemini-4-flash",
                "gemini-3-flash",
                "gemini-2.5-flash",
                "claude-sonnet",
                "gpt-4.1-mini",
                "o4-mini",
                "deepseek-reasoner",
                "deepseek-chat",
            ],
            &[
                "gemini-4-neon",
                "gemini-4-pro",
                "gemini-3-pro",
                "gemini-2.5-pro",
                "gpt-5",
                "gpt-4.1",
                "gpt-4o",
                "o3",
                "mistral-large",
                "grok",
            ],
            &[
                "claude-opus",
                "claude-mythos",
                "claude-fable",
                "gemini-4-ultra",
            ],
            &["haiku", "4o-mini", "flash"],
        ],
    );
    (
        tier,
        model_price_sum(&model.id).unwrap_or(if cfg!(feature = "agents") {
            u64::MAX / 2
        } else {
            0
        }),
        lower,
    )
}

fn larger_profile_rank(model: &ModelDescriptor) -> (u8, u64, String) {
    let lower = model.id.to_ascii_lowercase();
    let tier = if lower.contains("gemini-4-neon")
        || lower.contains("claude-opus-5")
        || (lower.contains("gpt-5") && !lower.contains("mini") && !lower.contains("nano"))
    {
        0
    } else if [
        "gemini-4-ultra",
        "gemini-4-pro",
        "claude-mythos",
        "claude-fable",
        "claude-opus",
        "o3",
    ]
    .iter()
    .any(|n| lower.contains(n))
    {
        1
    } else if [
        "gemini-3-pro",
        "gemini-2.5-pro",
        "claude-sonnet-5",
        "claude-sonnet",
        "deepseek-reasoner",
        "mistral-large",
        "grok",
    ]
    .iter()
    .any(|n| lower.contains(n))
        || ((lower.contains("gpt-4.1") || lower.contains("gpt-4o")) && !lower.contains("mini"))
    {
        2
    } else if [
        "gemini-4-hydrogen",
        "gemini-4-flash",
        "gpt-5-mini",
        "o4-mini",
    ]
    .iter()
    .any(|n| lower.contains(n))
    {
        3
    } else {
        4
    };
    let inv_price = model_price_sum(&model.id).map_or(
        if cfg!(feature = "agents") {
            u64::MAX / 2
        } else {
            0
        },
        |s| u64::MAX.saturating_sub(s),
    );
    (tier, inv_price, lower)
}

fn select_ranked_model(
    config: &agent_provider_config::ProviderConfig,
    policy: &DestinationPolicy,
    rank: fn(&ModelDescriptor) -> (u8, u64, String),
) -> Option<String> {
    let mut profiles: Vec<&ProviderProfile> = config
        .profiles
        .iter()
        .filter(|p| p.enabled && p.sign_in.is_none() && policy.permits(p) && !p.models.is_empty())
        .collect();
    if let Some(pref) = config
        .interaction_models
        .get(Interaction::Task.id())
        .map(|s| s.profile.as_str())
        .or(config.default_profile.as_deref())
    {
        profiles.sort_by_key(|p| usize::from(p.id != pref));
    }
    profiles.into_iter().find_map(|p| {
        p.models
            .iter()
            .filter(|m| !is_non_analytical_model(&m.id))
            .min_by(|a, b| rank(a).cmp(&rank(b)))
            .map(|m| format!("{}/{}", p.id, m.id))
    })
}

fn select_lowest_high_tier_model_with_policy(
    config: &agent_provider_config::ProviderConfig,
    policy: &DestinationPolicy,
) -> Option<String> {
    if let Some((p, m)) = config.interaction_selection(Interaction::OneShot)
        && p.enabled
        && p.sign_in.is_none()
        && policy.permits(p)
    {
        return Some(format!("{}/{}", p.id, m.id));
    }
    select_ranked_model(config, policy, lowest_high_tier_rank)
}

fn select_larger_profile_model_with_policy(
    config: &agent_provider_config::ProviderConfig,
    policy: &DestinationPolicy,
) -> Option<String> {
    select_ranked_model(config, policy, larger_profile_rank)
}

#[must_use]
pub fn select_lowest_high_tier_model(
    config: &agent_provider_config::ProviderConfig,
) -> Option<String> {
    select_lowest_high_tier_model_with_policy(config, &DestinationPolicy::Any)
}

#[must_use]
pub fn select_larger_profile_model(
    config: &agent_provider_config::ProviderConfig,
) -> Option<String> {
    select_larger_profile_model_with_policy(config, &DestinationPolicy::Any)
}

/// A person's choice for one kind of work, read from their store: the
/// provider, the model and the key.
struct Resolved {
    profile: ProviderProfile,
    model: ModelDescriptor,
    key: Option<zeroize::Zeroizing<String>>,
}

impl Resolved {
    /// Use the ordinary answer allowance for an initial device analysis whose
    /// hosted model lists no maximum. Do this after resolution, before the same
    /// request goes through reservation and delivery.
    fn bounded_upload(
        &self,
        dispatch: Option<&crate::person_device_context::ReviewDispatch>,
        request: &ModelRequest,
    ) -> Option<ModelRequest> {
        let cap = self.upload_limit(dispatch)?;
        if request.max_output_tokens <= cap {
            return None;
        }
        Some(ModelRequest {
            max_output_tokens: cap,
            ..request.clone()
        })
    }

    fn upload_limit(
        &self,
        dispatch: Option<&crate::person_device_context::ReviewDispatch>,
    ) -> Option<u32> {
        let dispatch = dispatch?;
        if dispatch.profile_review() == Some(true)
            && let Some(limits) = self.profile_limits()
        {
            return Some(limits.output);
        }
        if dispatch.scheduled()
            || self.model.max_output_tokens.is_some()
            || self.model.request_limits.is_some()
            || !agent_provider_config::transform::is_openai_api(&self.profile)
            || self.profile.omit_params.iter().any(|field| {
                matches!(
                    field.as_str(),
                    "max_tokens" | "max_completion_tokens" | "max_output_tokens"
                )
            })
        {
            return None;
        }
        let cap = self.model.output_tokens();
        (cap != 0).then_some(cap)
    }

    /// Whether the model takes everything `request` carries.
    fn takes(&self, request: &ModelRequest) -> Result<(), ModelRefusal> {
        // The person's choice can change between preparing the turn and
        // sending it, including between two calls in the same turn.
        if !self.model.tool_calling
            && (!request.tools.is_empty()
                || request.tool_choice == ToolChoice::Required
                || request
                    .messages
                    .iter()
                    .flat_map(|m| &m.content)
                    .any(|part| matches!(part, Content::ToolCall(_) | Content::ToolResult(_))))
        {
            return Err(ModelRefusal::CannotTake {
                model: self.model.display_label().to_owned(),
                what: Input::Tools,
            });
        }
        let pictured = request
            .messages
            .iter()
            .flat_map(|message| &message.content)
            .any(|part| matches!(part, Content::Image { .. }));
        if pictured && !self.model.vision {
            return Err(ModelRefusal::CannotTake {
                model: self.model.display_label().to_owned(),
                what: Input::Picture,
            });
        }
        Ok(())
    }

    fn linked(&self) -> Linked {
        Linked {
            provider: self.profile.display_label().to_owned(),
            provider_id: self.profile.id.clone(),
            protocol: self.profile.protocol,
            model: self.model.clone(),
        }
    }
}

/// The provider and model `named` names in `config`, as provider/model: the
/// Whether `offered` matches `wanted`, by id (with or without `models/`), or by label.
fn model_matches(offered: &ModelDescriptor, wanted: &str) -> bool {
    let bare = offered.id.strip_prefix("models/").unwrap_or(&offered.id);
    let wanted_bare = wanted.strip_prefix("models/").unwrap_or(wanted);
    offered.id.eq_ignore_ascii_case(wanted)
        || bare.eq_ignore_ascii_case(wanted_bare)
        || offered.label.eq_ignore_ascii_case(wanted)
}

/// provider by its id or else by the name the person gave it, whatever the
/// case, switched on, and a model it offers. A model's own name may hold a
/// slash; a provider is named up to the first. Also matches a bare model name
/// across enabled providers.
fn named_selection<'a>(
    config: &'a agent_provider_config::ProviderConfig,
    named: &str,
) -> Option<(&'a ProviderProfile, &'a ModelDescriptor)> {
    let trimmed = named.trim();
    if trimmed.is_empty() {
        return None;
    }
    let on = || config.profiles.iter().filter(|profile| profile.enabled);
    if let Some((provider, model)) = trimmed.split_once('/') {
        if let Some(pair) = review::exact_selection(config, provider.trim(), model.trim()) {
            return Some(pair);
        }
        let model = model.trim();
        if let Some(found) = on().find_map(|profile| {
            profile
                .models
                .iter()
                .find(|offered| model_matches(offered, model))
                .map(|found| (profile, found))
        }) {
            return Some(found);
        }
    }
    on().find_map(|profile| {
        profile
            .models
            .iter()
            .find(|offered| model_matches(offered, trimmed))
            .map(|found| (profile, found))
    })
}

/// The other kind of a person's main thread: their assistant answers there
/// as a request and works there as a task, and Settings chooses one model
/// for both with one ask. A sub-agent with no dedicated model falls back to
/// the person's task model.
const fn beside_in_main_thread(kind: Interaction) -> Option<Interaction> {
    match kind {
        Interaction::Task => Some(Interaction::Request),
        Interaction::Request | Interaction::Subtask => Some(Interaction::Task),
        Interaction::OneShot | Interaction::Classifier | Interaction::Dictation => None,
    }
}

/// What the person whose store is `root` chose for `kind`, with its key:
/// the model `named` names where their settings hold it
/// ([`ModelAnswerer::naming`]), else the model chosen for the kind, else their
/// default provider's default model, else for a kind of their main thread
/// the model they chose for its other kind ([`beside_in_main_thread`]): a
/// device that chooses the two with two asks leaves one of them unnamed for
/// a moment, and a message of that moment is answered by the one model its
/// person did choose, not told that none is linked.
fn resolve(
    root: &Path,
    (kind, named): (Interaction, Option<(&str, bool)>),
    workspace: Option<WorkspaceCheck<'_>>,
    private_addresses: bool,
    provider: &dyn ModelProvider,
) -> Result<Resolved, ModelRefusal> {
    // A person who never set anything up keeps no store, and asking about
    // them makes none.
    if !root.is_dir() {
        return Err(ModelRefusal::NoModelLinked { kind });
    }
    let config = provider_config(root);
    let named = match named {
        Some((name, true)) => {
            let (provider, model) = name.split_once('/').unwrap_or(("", name));
            Some(
                review::exact_selection(&config, provider.trim(), model.trim()).ok_or_else(
                    || ModelRefusal::ChoiceUnusable {
                        kind,
                        provider: provider.to_owned(),
                        model: model.to_owned(),
                    },
                )?,
            )
        }
        Some((name, false)) => named_selection(&config, name),
        None => None,
    };
    let (profile, model) = match (named, config.interaction_models.get(kind.id())) {
        (Some(named), _) => named,
        (None, Some(chosen)) => {
            config
                .interaction_selection(kind)
                .ok_or_else(|| ModelRefusal::ChoiceUnusable {
                    kind,
                    provider: config
                        .profiles
                        .iter()
                        .find(|profile| profile.id == chosen.profile)
                        .map(|profile| profile.display_label().to_owned())
                        .unwrap_or_default(),
                    model: chosen.model.clone(),
                })?
        }
        (None, None) => config
            .active_profile()
            .and_then(|profile| {
                let default = profile.default_model.as_ref()?;
                let model = profile.models.iter().find(|model| &model.id == default)?;
                Some((profile, model))
            })
            .or_else(|| {
                beside_in_main_thread(kind).and_then(|other| config.interaction_selection(other))
            })
            .ok_or(ModelRefusal::NoModelLinked { kind })?,
    };
    let named = || profile.display_label().to_owned();
    may_send(workspace, &config, profile, |c| {
        private_addresses || c.device.is_some() || provider.reaches(&c.endpoint)
    })?;
    // A provider a device of the person's serves is called by that device, at its own address and
    // on its own network: this host reaches neither, and judges neither.
    let device = profile.device.is_some();
    let public = !device && provider.reaches(&profile.endpoint);
    if !device && !public && !private_addresses {
        return Err(ModelRefusal::AddressRefused { provider: named() });
    }
    // A signed-in provider is asked with an access token minted from the grant
    // the vault keeps, refreshed before the call ([`Models::fresh_access`]).
    if profile.sign_in.is_some() {
        if profile.sign_in_issuer().is_none() {
            return Err(ModelRefusal::NoKey { provider: named() });
        }
        if !key_kept(profile) {
            return Err(ModelRefusal::SignedOut { provider: named() });
        }
    } else if !key_kept(profile) && public {
        // Only a server on the operator's own network may take no key.
        return Err(ModelRefusal::NoKey { provider: named() });
    }
    // The key itself is read from the workspace's vault for the call
    // ([`ModelAnswerer::answer`]).
    Ok(Resolved {
        profile: profile.clone(),
        model: model.clone(),
        key: None,
    })
}

#[cfg(test)]
mod tier_selection_tests {
    #![allow(clippy::unwrap_used, reason = "in a test these are assertions")]

    use agent_provider_config::{AgentModel, ProviderConfig};

    use super::*;

    fn cfg(id: &str, endpoint: &str, models: &[&str]) -> ProviderConfig {
        ProviderConfig {
            default_profile: Some(id.into()),
            profiles: vec![ProviderProfile {
                id: id.into(),
                label: id.into(),
                endpoint: endpoint.into(),
                enabled: true,
                models: models
                    .iter()
                    .map(|m| ModelDescriptor {
                        id: (*m).into(),
                        label: (*m).into(),
                        ..ModelDescriptor::default()
                    })
                    .collect(),
                default_model: models.first().map(|m| (*m).into()),
                ..ProviderProfile::default()
            }],
            ..ProviderConfig::default()
        }
    }

    #[test]
    fn tier_and_gemini_decision_selection_and_parsing() {
        let mut google = cfg(
            "google",
            "https://generativelanguage.googleapis.com",
            &[
                "models/gemini-decision-1",
                "text-embedding-004",
                "gemini-4-neon",
                "gemini-4-hydrogen",
                "gemini-4-flash",
            ],
        );
        assert_eq!(
            (
                select_lowest_high_tier_model(&google).as_deref(),
                select_larger_profile_model(&google).as_deref()
            ),
            (
                Some("google/gemini-4-hydrogen"),
                Some("google/gemini-4-neon")
            )
        );
        assert_eq!(
            select_gemini_decision_profile(&google).map(|p| p.id.as_str()),
            Some("google")
        );

        google.interaction_models.insert(
            Interaction::OneShot.id().into(),
            AgentModel {
                profile: "google".into(),
                model: "gemini-4-flash".into(),
            },
        );
        assert_eq!(
            select_lowest_high_tier_model(&google).as_deref(),
            Some("google/gemini-4-flash")
        );

        let anth = cfg(
            "anthropic",
            "https://api.anthropic.com",
            &["claude-opus-5-5", "claude-sonnet-5", "claude-haiku-5"],
        );
        assert_eq!(
            (
                select_lowest_high_tier_model(&anth).as_deref(),
                select_larger_profile_model(&anth).as_deref()
            ),
            (
                Some("anthropic/claude-sonnet-5"),
                Some("anthropic/claude-opus-5-5")
            )
        );
        let oai = cfg(
            "openai",
            "https://api.openai.com",
            &[
                "gpt-5",
                "gpt-5-mini",
                "gpt-5-nano",
                "text-embedding-3-large",
            ],
        );
        assert_eq!(
            (
                select_lowest_high_tier_model(&oai).as_deref(),
                select_larger_profile_model(&oai).as_deref()
            ),
            (Some("openai/gpt-5-mini"), Some("openai/gpt-5"))
        );

        google.profiles.extend(anth.profiles);
        google.interaction_models.insert(
            Interaction::Classifier.id().into(),
            AgentModel {
                profile: "anthropic".into(),
                model: "claude-haiku-5".into(),
            },
        );
        assert!(select_gemini_decision_profile(&google).is_none());

        let yes = parse_gemini_decision_answer(
            br#"{"answers":{"decide":{"noul":0.91,"confidence":0.96}},"usage":{"total_input_tokens":142}}"#,
        )
        .unwrap();
        let no = parse_gemini_decision_answer(
            br#"{"answers":{"decide":{"noul":0.18}},"usage":{"totalInputTokens":88}}"#,
        )
        .unwrap();
        assert!(yes.yes && yes.input_tokens == 142 && !no.yes && no.input_tokens == 88);
        let multi = parse_gemini_decisions_answer(
            br#"{"answers":{"needs_reply":{"noul":0.95,"confidence":0.95},"is_automated_noise":{"noul":0.02,"confidence":0.98}},"usage":{"total_input_tokens":210}}"#,
        )
        .unwrap();
        assert_eq!((multi.answers.len(), multi.input_tokens), (2, 210));
        assert!(multi.answers["needs_reply"].yes && !multi.answers["is_automated_noise"].yes);
        assert!(parse_gemini_decision_answer(br#"{"answers":{}}"#).is_none());
    }
}

#[cfg(test)]
#[path = "model_answers_tests.rs"]
pub(crate) mod model_answers_tests;
