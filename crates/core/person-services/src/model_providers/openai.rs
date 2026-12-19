//! Signing a person in with their `OpenAI` account on the server.
//!
//! Local deployments use Sign in with `ChatGPT` (authorization code and
//! PKCE). Hosts without a browser on the same machine use device codes.
//!
//! The grant is kept in the workspace's vault in the place a provider's key
//! takes, bound to the backend it is sent to, and refreshed there before it
//! expires or when the backend turns it away. No answer, log line or
//! `Debug` output carries a token.
//!
//! With [`AccountUse::ApiUsage`] the server has `OpenAI` issue an API key for
//! the account's API organisation instead, as Codex does, and keeps that as
//! an ordinary `OpenAI` provider key.

mod browser;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_provider_config::presets::{CHATGPT_ENDPOINT, Preset};
use agent_provider_config::{ProviderConfig, ProviderProfile, SignInIssuer, transform};
use serde::{Deserialize, Serialize};
use tilo_net::proxy::host::guarded_client;
use tilo_workspace_records::models::{AccountUse, ProviderView, SignInStarted, SignInState};
use zeroize::Zeroizing;

use super::sign_in::account_in_claims;
use super::{Reach, listing, merged};
use crate::model_answers::{ModelRefusal, Models};
use crate::person_settings::{
    ProviderKeys, key_kept, provider_config, save_named_key, save_provider_config, view_of,
};

/// Codex's public client, the one `OpenAI` signs a `ChatGPT` plan in to.
const CODEX_CLIENT: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
/// Where `OpenAI` signs its accounts in.
const OPENAI_ISSUER: &str = "https://auth.openai.com";
/// How long a person has to enter their code, as Codex gives them.
const SIGN_IN_LIFETIME: Duration = Duration::from_secs(15 * 60);
/// How long one request to `OpenAI`'s sign-in may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long before it expires an access token is refreshed.
const REFRESH_AHEAD_SECS: u64 = 5 * 60;
/// The most of an answer of `OpenAI`'s sign-in read.
const MAX_ANSWER_BYTES: usize = 64 * 1024;

/// Where this server signs people in to `OpenAI` and reaches their plan: the
/// real addresses, unless its operator or a test names others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenAiSignIn {
    /// `OpenAI`'s sign-in, without a trailing slash.
    pub issuer: String,
    /// The `ChatGPT` backend a signed-in plan is asked at.
    pub backend: String,
    /// `OpenAI`'s API, which an API key issued at sign-in is used at.
    pub api: String,
    /// The client signed in as.
    pub client_id: String,
}

impl Default for OpenAiSignIn {
    fn default() -> Self {
        Self {
            issuer: OPENAI_ISSUER.to_owned(),
            backend: CHATGPT_ENDPOINT.to_owned(),
            api: Preset::OPENAI.endpoint().to_owned(),
            client_id: CODEX_CLIENT.to_owned(),
        }
    }
}

impl OpenAiSignIn {
    fn issuer(&self) -> &str {
        self.issuer.trim_end_matches('/')
    }

    fn page(&self) -> String {
        format!("{}/codex/device", self.issuer())
    }

    fn token_url(&self) -> String {
        format!("{}/oauth/token", self.issuer())
    }
}

/// A `ChatGPT` plan's grant, as the vault keeps it.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Grant {
    access_token: String,
    refresh_token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    id_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registration: Option<browser::Registration>,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Grant([redacted])")
    }
}

impl Drop for Grant {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
    }
}

impl Grant {
    /// The grant a vault entry holds; `None` for anything else.
    pub(crate) fn read(kept: &str) -> Option<Self> {
        tilo_failure::ignored!(
            "a vault entry that is not a grant is a typed key, which this reads as no grant",
            serde_json::from_str(kept)
        )
        .ok()
    }

    fn sealed(&self) -> Zeroizing<String> {
        Zeroizing::new(serde_json::to_string(self).unwrap_or_default())
    }

    /// The access token, for the request's own header.
    pub(crate) fn access(&self) -> Zeroizing<String> {
        Zeroizing::new(self.access_token.clone())
    }

    /// Whether the access token expires within a few minutes of `now`
    /// (seconds since the epoch). One that says nothing of when is used
    /// until the backend turns it away.
    fn stale(&self, now: u64) -> bool {
        if let Some(registration) = &self.registration {
            return registration.expires <= now.saturating_add(REFRESH_AHEAD_SECS);
        }
        transform::token_claims(&self.access_token)
            .and_then(|claims| claims.get("exp")?.as_u64())
            .is_some_and(|expires| expires <= now.saturating_add(REFRESH_AHEAD_SECS))
    }
}

/// What `OpenAI` grants at the end of a sign-in and at each refresh.
#[derive(Deserialize)]
struct Tokens {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    scope: Option<String>,
    expires_in: Option<u64>,
}

impl Drop for Tokens {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        for token in [
            &mut self.access_token,
            &mut self.refresh_token,
            &mut self.id_token,
        ]
        .into_iter()
        .flatten()
        {
            token.zeroize();
        }
    }
}

fn now_secs() -> u64 {
    tilo_clock::unix_now()
}

/// A `ChatGPT` sign-in begun: what the person enters, how its wait goes, and
/// the task that waits.
pub(super) struct Started {
    pub(super) begun: SignInStarted,
    pub(super) state: tokio::sync::watch::Receiver<SignInState>,
    pub(super) task: tokio::task::AbortHandle,
}

impl crate::PersonServices {
    /// Sign this server's people in to `OpenAI` at `sign_in`'s addresses in
    /// place of the real ones: an operator's own proxy, or a test's fake.
    pub fn sign_in_to_openai_at(&self, sign_in: OpenAiSignIn) {
        *self
            .inner
            .models
            .openai
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = sign_in;
    }

    fn openai(&self) -> OpenAiSignIn {
        self.inner.models.openai()
    }

    /// Begin `person`'s sign-in with `OpenAI` for `workspace`
    /// ([`BEGIN_SIGN_IN`]): ask `OpenAI` for a code, and answer where it is
    /// entered with the task that waits for the person and keeps the grant.
    /// Whoever keeps the begun sign-ins registers the task.
    ///
    /// [`BEGIN_SIGN_IN`]: tilo_workspace_records::models::BEGIN_SIGN_IN
    pub(super) async fn start_chatgpt_sign_in(
        &self,
        (person, workspace): ([u8; 32], &str),
        using: AccountUse,
        reach: Reach,
        call: Option<tilo_actions::remote::InvokeRequest>,
    ) -> Result<Started, String> {
        let openai = self.openai();
        if using == AccountUse::Subscription
            && openai == OpenAiSignIn::default()
            && let Some(path) = std::env::var_os("TILO_CHATGPT_LOCAL_HOST")
        {
            return self
                .start_browser_sign_in((person, workspace), reach, call, Path::new(&path))
                .await;
        }
        let code: UserCode = post_json(
            &reach,
            &format!("{}/api/accounts/deviceauth/usercode", openai.issuer()),
            &serde_json::json!({ "client_id": openai.client_id }),
        )
        .await
        .map_err(|failure| match failure {
            Failure::Status(404) => {
                "OpenAI does not offer signing in with a code right now.".to_owned()
            }
            other => other.words(),
        })?;
        let id = uuid::Uuid::new_v4().to_string();
        let tell = tokio::sync::watch::Sender::new(SignInState::Waiting);
        let state = tell.subscribe();
        let workspaces = self.clone();
        let device = code.clone();
        let workspace = workspace.to_owned();
        let page = openai.page();
        let task = tokio::spawn(async move {
            let outcome = workspaces
                .signed_in(
                    (&workspace, person),
                    &openai,
                    &device,
                    using,
                    &reach,
                    call.as_ref(),
                )
                .await;
            let state = match outcome {
                Ok(provider) => {
                    workspaces.person_settings_changed();
                    SignInState::Done { provider }
                }
                Err(reason) => SignInState::Failed { reason },
            };
            let _ = tell.send(state);
        })
        .abort_handle();
        let started = SignInStarted {
            sign_in: id,
            code: code.user_code,
            page,
        };
        Ok(Started {
            begun: started,
            state,
            task,
        })
    }

    /// Wait for the person to enter `code`, take the account's grant, and
    /// keep the provider it answers on: what one sign-in does from its code on.
    async fn signed_in(
        &self,
        (workspace, person): (&str, [u8; 32]),
        openai: &OpenAiSignIn,
        code: &UserCode,
        using: AccountUse,
        reach: &Reach,
        call: Option<&tilo_actions::remote::InvokeRequest>,
    ) -> Result<ProviderView, String> {
        let root = &self.workspace_root(workspace);
        // The person signs in themselves: the use of what is kept is theirs, and the write keeps
        // the call that began the sign-in as they signed it.
        let asker = tilo_member_types::Acting::person(hex::encode(person));
        let vault = self.vault_for(workspace, &asker);
        let vault = call.map_or(vault, |call| vault.serving(call));
        let keys = ProviderKeys::of(vault, "");
        let granted = tokio::time::timeout(SIGN_IN_LIFETIME, entered(openai, code, reach))
            .await
            .map_err(|_| "The code expired before it was entered. Begin again.".to_owned())??;
        let tokens: Tokens = post_form(
            reach,
            &openai.token_url(),
            &[
                ("grant_type", "authorization_code"),
                ("code", &granted.authorization_code),
                (
                    "redirect_uri",
                    &format!("{}/deviceauth/callback", openai.issuer()),
                ),
                ("client_id", &openai.client_id),
                ("code_verifier", &granted.code_verifier),
            ],
        )
        .await
        .map_err(|failure| failure.words())?;
        let (Some(access_token), Some(refresh_token)) =
            (tokens.access_token.clone(), tokens.refresh_token.clone())
        else {
            return Err("OpenAI granted no access to the account.".to_owned());
        };
        let id_token = tokens.id_token.clone().unwrap_or_default();
        let account = account_in_claims(&id_token).unwrap_or_default();
        match using {
            AccountUse::Subscription => {
                let grant = Grant {
                    access_token,
                    refresh_token,
                    id_token,
                    registration: None,
                };
                let mut profile = kept_provider(root, openai, using)?;
                keys.put_named(&mut profile, &grant.sealed(), &account)
                    .await?;
                save_named_key(root, &profile)?;
                listed_and_chosen(root, profile, &grant.access(), reach).await
            }
            AccountUse::ApiUsage => {
                drop((access_token, refresh_token));
                let key = api_key(openai, &id_token, reach).await?;
                let mut profile = kept_provider(root, openai, using)?;
                keys.put_named(&mut profile, &key, &account).await?;
                save_named_key(root, &profile)?;
                listed_and_chosen(root, profile, &key, reach).await
            }
        }
    }
}

impl Models {
    fn openai(&self) -> OpenAiSignIn {
        self.openai
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The access token of the grant the workspace's vault (`keys`) keeps for
    /// `profile`, refreshed first when it expires soon, or with `force`
    /// when the backend just turned it away.
    pub(crate) async fn chatgpt_access(
        &self,
        (keys, root): (ProviderKeys<'_>, &Path),
        profile: &ProviderProfile,
        force: bool,
    ) -> Result<Zeroizing<String>, ModelRefusal> {
        let signed_out = || ModelRefusal::SignedOut {
            provider: profile.display_label().to_owned(),
        };
        let _one = self.sign_ins.refreshing.lock().await;
        // The settings are read again: what `profile` named may have been replaced since.
        let profile = &provider_config(root)
            .profiles
            .into_iter()
            .find(|kept| kept.id == profile.id)
            .ok_or_else(signed_out)?;
        let kept = keys
            .get(profile)
            .await
            .map_err(|_| ModelRefusal::SettingsUnreadable)?
            .ok_or_else(signed_out)?;
        let grant = Grant::read(&kept).ok_or_else(signed_out)?;
        if !force && !grant.stale(now_secs()) {
            return Ok(grant.access());
        }
        let openai = self.openai();
        let reach = Reach::of(self);
        let refreshed: Tokens = if let Some(registration) = &grant.registration {
            browser::refresh(&reach, registration, &grant.refresh_token).await
        } else {
            post_json(
                &reach,
                &openai.token_url(),
                &serde_json::json!({
                    "client_id": openai.client_id,
                    "grant_type": "refresh_token",
                    "refresh_token": grant.refresh_token,
                    "scope": "openid profile email",
                }),
            )
            .await
        }
        .map_err(|failure| match failure {
            // Turned away: only signing in again mends it.
            Failure::Status(400 | 401 | 403) => signed_out(),
            other => {
                tracing::info!(failure = %other.words(), "a ChatGPT sign-in was not refreshed");
                ModelRefusal::Provider(agent_provider_config::protocol::ModelError::new(
                    agent_provider_config::protocol::ErrorKind::Unavailable,
                ))
            }
        })?;
        let renewed = Grant {
            registration: grant.registration.clone().map(|mut registration| {
                registration.expires =
                    now_secs().saturating_add(refreshed.expires_in.unwrap_or_default());
                registration
            }),
            access_token: refreshed
                .access_token
                .clone()
                .unwrap_or_else(|| grant.access_token.clone()),
            refresh_token: refreshed
                .refresh_token
                .clone()
                .unwrap_or_else(|| grant.refresh_token.clone()),
            id_token: refreshed
                .id_token
                .clone()
                .unwrap_or_else(|| grant.id_token.clone()),
        };
        let sealed = renewed.sealed();
        let reference = crate::person_settings::key_reference(profile).ok_or_else(signed_out)?;
        keys.vault()
            .renew_sign_in(&reference, sealed)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "a refreshed ChatGPT sign-in was not kept");
                ModelRefusal::SettingsUnreadable
            })?;
        Ok(renewed.access())
    }
}

/// `OpenAI`'s one-time code for a sign-in.
#[derive(Clone, Deserialize)]
#[expect(
    clippy::struct_field_names,
    reason = "OpenAI's own name for the code, as it writes it"
)]
struct UserCode {
    device_auth_id: String,
    #[serde(alias = "usercode")]
    user_code: String,
    /// Seconds between two asks; `OpenAI` writes it as a string.
    #[serde(default, deserialize_with = "seconds")]
    interval: u64,
}

fn seconds<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Written {
        Number(u64),
        Text(String),
    }
    Ok(match Written::deserialize(deserializer)? {
        Written::Number(seconds) => seconds,
        Written::Text(text) => text.trim().parse().map_err(serde::de::Error::custom)?,
    })
}

/// What `OpenAI` hands over once the code was entered.
#[derive(Deserialize)]
struct Granted {
    authorization_code: String,
    code_verifier: String,
}

/// Ask `OpenAI` whether `code` was entered, every few seconds as it says,
/// until it was.
async fn entered(openai: &OpenAiSignIn, code: &UserCode, reach: &Reach) -> Result<Granted, String> {
    let every = Duration::from_secs(code.interval.clamp(1, 30));
    let url = format!("{}/api/accounts/deviceauth/token", openai.issuer());
    let asking = serde_json::json!({
        "device_auth_id": code.device_auth_id,
        "user_code": code.user_code,
    });
    let mut unanswered = 0_u32;
    loop {
        tokio::time::sleep(every).await;
        match post_json::<Granted>(reach, &url, &asking).await {
            Ok(granted) => return Ok(granted),
            // Not entered yet.
            Err(Failure::Status(403 | 404)) => unanswered = 0,
            // A connection lost now and then is asked again.
            Err(Failure::Unreachable) if unanswered < 5 => {
                unanswered = unanswered.saturating_add(1);
            }
            Err(failure) => return Err(failure.words()),
        }
    }
}

/// An API key for the account's API organisation, issued for its id token.
async fn api_key(
    openai: &OpenAiSignIn,
    id_token: &str,
    reach: &Reach,
) -> Result<Zeroizing<String>, String> {
    if id_token.is_empty() {
        return Err("OpenAI did not say which account signed in.".to_owned());
    }
    let issued: Tokens = post_form(
        reach,
        &openai.token_url(),
        &[
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:token-exchange",
            ),
            ("client_id", &openai.client_id),
            ("requested_token", "openai-api-key"),
            ("subject_token", id_token),
            (
                "subject_token_type",
                "urn:ietf:params:oauth:token-type:id_token",
            ),
        ],
    )
    .await
    .map_err(|failure| match failure {
        Failure::Status(400..=403) => "OpenAI issued no API key for this account. It may have \
             no API organisation yet: set one up at platform.openai.com, or sign in to use your \
             ChatGPT plan instead."
            .to_owned(),
        other => other.words(),
    })?;
    issued
        .access_token
        .clone()
        .map(Zeroizing::new)
        .ok_or_else(|| "OpenAI issued no API key for this account.".to_owned())
}

/// The provider an account `using` answers as: the one kept already, or a new
/// one. A plan's provider signs in; API usage is `OpenAI`'s API with a key.
fn kept_provider(
    root: &Path,
    openai: &OpenAiSignIn,
    using: AccountUse,
) -> Result<ProviderProfile, String> {
    let mut config = provider_config(root);
    let is_it = |profile: &ProviderProfile| match using {
        AccountUse::Subscription => {
            profile.sign_in_issuer() == Some(SignInIssuer::ChatGpt)
                && profile.endpoint.trim_end_matches('/') == openai.backend.trim_end_matches('/')
        }
        AccountUse::ApiUsage => {
            profile.sign_in.is_none()
                && profile.endpoint.trim_end_matches('/') == openai.api.trim_end_matches('/')
        }
    };
    if let Some(kept) = config.profiles.iter_mut().find(|profile| is_it(profile)) {
        kept.enabled = true;
        let kept = kept.clone();
        save_provider_config(root, &config)?;
        return Ok(kept);
    }
    let mut profile = match using {
        AccountUse::Subscription => {
            let mut profile = Preset::CHATGPT.profile();
            profile.endpoint.clone_from(&openai.backend);
            profile
        }
        AccountUse::ApiUsage => {
            let mut profile = Preset::OPENAI.profile();
            profile.endpoint.clone_from(&openai.api);
            profile
        }
    };
    profile.enabled = true;
    config.profiles.push(profile.clone());
    save_provider_config(root, &config)?;
    Ok(profile)
}

/// List `profile`'s models with `key`, keep them, and where no default
/// answers yet, make the first the default: a person who just signed in can use
/// it at once.
async fn listed_and_chosen(
    root: &Path,
    profile: ProviderProfile,
    key: &str,
    reach: &Reach,
) -> Result<ProviderView, String> {
    let listed = listing(&profile, Some(key), reach)
        .await
        .unwrap_or_default();
    let mut config = provider_config(root);
    let none_chosen = !default_answers(&config);
    let kept = config
        .profiles
        .iter_mut()
        .find(|kept| kept.id == profile.id)
        .ok_or_else(|| "That provider is not kept here".to_owned())?;
    if !listed.is_empty() {
        kept.models = merged(
            std::mem::take(&mut kept.models),
            listed,
            &std::collections::BTreeSet::default(),
        );
    }
    if none_chosen && let Some(first) = kept.models.first() {
        kept.default_model = Some(first.id.clone());
        config.default_profile = Some(profile.id.clone());
    }
    let kept = config
        .profiles
        .iter()
        .find(|kept| kept.id == profile.id)
        .cloned()
        .ok_or_else(|| "That provider is not kept here".to_owned())?;
    save_provider_config(root, &config)?;
    Ok(view_of(&kept))
}

/// Whether the default model is one that can answer: its provider is kept
/// and reached with a key or a grant.
fn default_answers(config: &ProviderConfig) -> bool {
    config
        .default_profile
        .as_ref()
        .and_then(|id| config.profiles.iter().find(|profile| profile.id == *id))
        .is_some_and(|profile| profile.default_model.is_some() && key_kept(profile))
}

/// Why a request to `OpenAI`'s sign-in got no answer it could use.
enum Failure {
    Unreachable,
    Status(u16),
    Unreadable,
}

impl Failure {
    fn words(&self) -> String {
        match self {
            Self::Unreachable => "OpenAI could not be reached. Try again in a moment.".to_owned(),
            Self::Status(status) => format!("OpenAI refused the sign-in ({status})."),
            Self::Unreadable => "OpenAI answered something unexpected.".to_owned(),
        }
    }
}

async fn post_json<T: serde::de::DeserializeOwned>(
    reach: &Reach,
    url: &str,
    body: &serde_json::Value,
) -> Result<T, Failure> {
    let body = serde_json::to_vec(body).map_err(|_| Failure::Unreadable)?;
    post(reach, url, "application/json", body).await
}

async fn post_form<T: serde::de::DeserializeOwned>(
    reach: &Reach,
    url: &str,
    fields: &[(&str, &str)],
) -> Result<T, Failure> {
    let body = Zeroizing::new(
        form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish(),
    );
    post(
        reach,
        url,
        "application/x-www-form-urlencoded",
        body.as_bytes().to_vec(),
    )
    .await
}

/// One request to `OpenAI`'s sign-in, at an address this server calls.
async fn post<T: serde::de::DeserializeOwned>(
    reach: &Reach,
    url: &str,
    content_type: &'static str,
    body: Vec<u8>,
) -> Result<T, Failure> {
    request(reach, url, Some((content_type, Zeroizing::new(body)))).await
}

async fn request<T: serde::de::DeserializeOwned>(
    reach: &Reach,
    url: &str,
    body: Option<(&'static str, Zeroizing<Vec<u8>>)>,
) -> Result<T, Failure> {
    let url = tilo_net::Url::parse(url).map_err(|_| Failure::Unreachable)?;
    tilo_net::proxy::host::check_destination(&url, reach.destinations)
        .map_err(|_| Failure::Unreachable)?;
    let client = guarded_client(reach.destinations, Arc::clone(&reach.lookup))
        .map_err(|_| Failure::Unreachable)?;
    let mut response = match body {
        Some((content_type, body)) => client
            .post(url)
            .header("content-type", content_type)
            .body(body.to_vec()),
        None => client.get(url),
    }
    .timeout(REQUEST_TIMEOUT)
    .header("accept", "application/json")
    .send()
    .await
    .map_err(|error| {
        tracing::info!(error = %error.without_url(), "OpenAI's sign-in did not answer");
        Failure::Unreachable
    })?;
    let status = response.status().as_u16();
    if !(200..=299).contains(&status) {
        return Err(Failure::Status(status));
    }
    let mut read = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Unreachable)? {
        if read.len().saturating_add(chunk.len()) > MAX_ANSWER_BYTES {
            return Err(Failure::Unreadable);
        }
        read.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&read).map_err(|_| Failure::Unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_sign_in_keeps_the_browser_registration_separate() {
        let root = tempfile::tempdir().unwrap();
        let openai = OpenAiSignIn::default();
        let mut browser = Preset::CHATGPT.profile();
        browser.endpoint.clone_from(&openai.api);
        let mut config = provider_config(root.path());
        config.profiles.push(browser.clone());
        save_provider_config(root.path(), &config).unwrap();

        let device = kept_provider(root.path(), &openai, AccountUse::Subscription).unwrap();
        assert_eq!(device.endpoint, openai.backend);
        assert_ne!(device.id, browser.id);
        let again = kept_provider(root.path(), &openai, AccountUse::Subscription).unwrap();
        assert_eq!(device.id, again.id);
        assert!(
            provider_config(root.path())
                .profiles
                .iter()
                .any(|kept| { kept.id == browser.id && kept.endpoint == browser.endpoint })
        );
    }
}
