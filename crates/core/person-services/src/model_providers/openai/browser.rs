//! Sign in with `ChatGPT` for a browser and agent on the same host.
//! <https://developers.openai.com/siwc/token-sharing-open-source/sign-in>
use super::{
    Failure, Grant, ProviderKeys, ProviderView, Reach, SIGN_IN_LIFETIME, SignInStarted,
    SignInState, Started, Tokens, account_in_claims, listed_and_chosen, now_secs, post_form,
    provider_config, save_provider_config,
};
use agent_provider_config::{SignInIssuer, presets::Preset};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tilo_oauth::loopback::{LoopbackCancel, LoopbackServer};

const RESOURCE: &str = "https://api.openai.com/v1";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const JWKS: &str = "https://auth.openai.com/.well-known/jwks.json";
const PLAN: &str = "chatgpt.tokens.use.direct";
const INCOMPLETE: &str = "ChatGPT didn’t finish signing in. Please try again.";
const IDENTITY: &str = "Tilo couldn’t verify the ChatGPT account.";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Registration {
    client: String,
    subject: String,
    host: String,
    scope: String,
    pub(super) expires: u64,
}

fn host_id(path: &Path) -> Result<String, String> {
    use std::io::Write as _;
    let problem = "Tilo couldn’t save this computer’s ChatGPT registration.";
    match std::fs::File::create_new(path) {
        Ok(mut file) => {
            let id = uuid::Uuid::new_v4().urn().to_string();
            file.write_all(id.as_bytes()).map_err(|_| problem)?;
            Ok(id)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let text = std::fs::read_to_string(path).map_err(|_| problem)?;
            let id = uuid::Uuid::parse_str(text.trim()).map_err(|_| problem)?;
            Ok(id.urn().to_string())
        }
        Err(_) => Err(problem.into()),
    }
}

struct Pending {
    state: String,
    nonce: String,
    pkce: tilo_oauth::Pkce,
    redirect: String,
    host: String,
    previous: Option<Registration>,
}

impl Pending {
    fn page(&self) -> String {
        let mut query = form_urlencoded::Serializer::new(String::new());
        if let Some(previous) = &self.previous {
            query.append_pair("client_id", &previous.client);
        } else {
            query
                .append_pair("client_id", "dynamic_agent_client")
                .append_pair("agent_name_hint", "Tilo");
        }
        query
            .append_pair("ext_agent_host_id", &self.host)
            .append_pair("redirect_uri", &self.redirect)
            .append_pair("response_type", "code")
            .append_pair(
                "scope",
                "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct",
            )
            .append_pair("resource", RESOURCE)
            .append_pair("state", &self.state)
            .append_pair("nonce", &self.nonce)
            .append_pair("code_challenge", &self.pkce.challenge)
            .append_pair("code_challenge_method", "S256");
        format!(
            "https://auth.openai.com/api/accounts/authorize?{}",
            query.finish()
        )
    }

    async fn exchange(self, reach: &Reach, server: LoopbackServer) -> Result<Grant, String> {
        let state = self.state;
        let (code, issued) = tokio::task::spawn_blocking(move || {
            server.wait_for_registration(&state, SIGN_IN_LIFETIME)
        })
        .await
        .map_err(|_| INCOMPLETE)?
        .map_err(|_| INCOMPLETE)?;
        let client = match (&self.previous, issued) {
            (Some(old), Some(id)) if old.client != id => return Err(IDENTITY.into()),
            (Some(old), _) => old.client.clone(),
            (None, Some(id)) if !id.is_empty() && id != "dynamic_agent_client" => id,
            _ => return Err(INCOMPLETE.into()),
        };
        let tokens: Tokens = post_form(
            reach,
            TOKEN,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("client_id", &client),
                ("code_verifier", &self.pkce.verifier),
                ("redirect_uri", &self.redirect),
                ("resource", RESOURCE),
            ],
        )
        .await
        .map_err(|_| INCOMPLETE)?;
        let scope = tokens.scope.as_deref().unwrap_or_default();
        if !scope.split_ascii_whitespace().any(|s| s == PLAN) {
            return Err(
                "ChatGPT plan access wasn’t granted. Allow plan access to use it here.".into(),
            );
        }
        let id_token = tokens.id_token.as_deref().ok_or(IDENTITY)?;
        let keys = super::request(reach, JWKS, None)
            .await
            .map_err(|_| IDENTITY)?;
        let subject = verify(id_token, &client, &self.nonce, &keys)?;
        if self.previous.is_some_and(|old| old.subject != subject) {
            return Err(IDENTITY.into());
        }
        Ok(Grant {
            access_token: tokens.access_token.clone().ok_or(INCOMPLETE)?,
            refresh_token: tokens.refresh_token.clone().ok_or(INCOMPLETE)?,
            id_token: id_token.to_owned(),
            registration: Some(Registration {
                client,
                subject,
                host: self.host,
                scope: scope.to_owned(),
                expires: now_secs().saturating_add(tokens.expires_in.ok_or(INCOMPLETE)?),
            }),
        })
    }
}

/// Only the issuer's RSA signing keys are eligible. No token-supplied key or URL
/// participates in verification.
fn verify(
    token: &str,
    client: &str,
    nonce: &str,
    keys: &serde_json::Value,
) -> Result<String, &'static str> {
    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
    let (signed, signature) = token.rsplit_once('.').ok_or(IDENTITY)?;
    let (header, payload) = signed.split_once('.').ok_or(IDENTITY)?;
    let decode = |s: &str| URL_SAFE_NO_PAD.decode(s).map_err(|_| IDENTITY);
    let header: serde_json::Value =
        serde_json::from_slice(&decode(header)?).map_err(|_| IDENTITY)?;
    let kid = header
        .get("kid")
        .ok_or(IDENTITY)?
        .as_str()
        .ok_or(IDENTITY)?;
    if header.get("alg").ok_or(IDENTITY)? != "RS256" {
        return Err(IDENTITY);
    }
    let key = keys
        .get("keys")
        .ok_or(IDENTITY)?
        .as_array()
        .ok_or(IDENTITY)?
        .iter()
        .find(|k| {
            k.get("kid").and_then(serde_json::Value::as_str) == Some(kid)
                && k.get("kty").and_then(serde_json::Value::as_str) == Some("RSA")
                && k.get("alg").and_then(serde_json::Value::as_str) == Some("RS256")
        })
        .ok_or(IDENTITY)?;
    let rsa = RsaPublicKeyComponents {
        n: decode(key.get("n").ok_or(IDENTITY)?.as_str().ok_or(IDENTITY)?)?,
        e: decode(key.get("e").ok_or(IDENTITY)?.as_str().ok_or(IDENTITY)?)?,
    };
    rsa.verify(
        &RSA_PKCS1_2048_8192_SHA256,
        signed.as_bytes(),
        &decode(signature)?,
    )
    .map_err(|_| IDENTITY)?;
    let claims: serde_json::Value =
        serde_json::from_slice(&decode(payload)?).map_err(|_| IDENTITY)?;
    if claims.get("iss").ok_or(IDENTITY)? != super::OPENAI_ISSUER
        || claims.get("aud").ok_or(IDENTITY)? != client
        || claims.get("nonce").ok_or(IDENTITY)? != nonce
        || claims
            .get("exp")
            .ok_or(IDENTITY)?
            .as_u64()
            .ok_or(IDENTITY)?
            <= now_secs()
    {
        return Err(IDENTITY);
    }
    claims
        .get("sub")
        .ok_or(IDENTITY)?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or(IDENTITY)
}

struct Stop(LoopbackCancel);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl crate::PersonServices {
    pub(super) async fn start_browser_sign_in(
        &self,
        (person, workspace): ([u8; 32], &str),
        reach: Reach,
        call: Option<tilo_actions::remote::InvokeRequest>,
        path: &Path,
    ) -> Result<Started, String> {
        let host = host_id(path)?;
        let root = self.workspace_root(workspace);
        let asker = tilo_member_types::Acting::person(hex::encode(person));
        let vault = self.vault_for(workspace, &asker);
        let vault = call.as_ref().map_or(vault, |call| vault.serving(call));
        let mut profile = provider_config(&root)
            .profiles
            .into_iter()
            .find(|p| p.sign_in_issuer() == Some(SignInIssuer::ChatGpt) && p.endpoint == RESOURCE)
            .unwrap_or_else(|| {
                let mut profile = Preset::CHATGPT.profile();
                profile.id = format!("chatgpt-{}", uuid::Uuid::new_v4());
                RESOURCE.clone_into(&mut profile.endpoint);
                profile.models_path = Some("models".to_owned());
                profile
            });
        let previous = ProviderKeys::of(vault, "")
            .get(&profile)
            .await?
            .and_then(|sealed| Grant::read(&sealed))
            .and_then(|grant| grant.registration.clone())
            .filter(|r| r.host == host);
        let server = LoopbackServer::bind().map_err(|_| INCOMPLETE)?;
        let pending = Pending {
            state: tilo_oauth::random_token().map_err(|_| INCOMPLETE)?,
            nonce: tilo_oauth::random_token().map_err(|_| INCOMPLETE)?,
            pkce: tilo_oauth::Pkce::generate().map_err(|_| INCOMPLETE)?,
            redirect: server.redirect_uri(),
            host,
            previous,
        };
        let begun = SignInStarted {
            sign_in: uuid::Uuid::new_v4().to_string(),
            code: String::new(),
            page: pending.page(),
        };
        let (tell, state) = tokio::sync::watch::channel(SignInState::Waiting);
        let stop = Stop(server.canceller());
        let services = self.clone();
        let workspace = workspace.to_owned();
        let task = tokio::spawn(async move {
            let _stop = stop;
            let result: Result<ProviderView, String> = async {
                let grant = pending.exchange(&reach, server).await?;
                let account = account_in_claims(&grant.id_token).unwrap_or_default();
                let vault = services.vault_for(&workspace, &asker);
                let vault = call.as_ref().map_or(vault, |call| vault.serving(call));
                profile.enabled = true;
                ProviderKeys::of(vault, "")
                    .put_named(&mut profile, &grant.sealed(), &account)
                    .await?;
                let mut config = provider_config(&root);
                config.profiles.retain(|p| p.id != profile.id);
                config.profiles.push(profile.clone());
                save_provider_config(&root, &config)?;
                listed_and_chosen(&root, profile, &grant.access(), &reach).await
            }
            .await;
            let _ = tell.send(match result {
                Ok(provider) => {
                    services.person_settings_changed();
                    SignInState::Done { provider }
                }
                Err(reason) => SignInState::Failed { reason },
            });
        })
        .abort_handle();
        Ok(Started { begun, state, task })
    }
}

pub(super) async fn refresh(
    reach: &Reach,
    registration: &Registration,
    token: &str,
) -> Result<Tokens, Failure> {
    let renewed: Tokens = post_form(
        reach,
        TOKEN,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &registration.client),
            ("refresh_token", token),
            ("resource", RESOURCE),
        ],
    )
    .await?;
    if renewed
        .scope
        .as_deref()
        .is_some_and(|s| !s.split_ascii_whitespace().any(|s| s == PLAN))
        || renewed.access_token.is_none()
        || renewed.expires_in.is_none()
    {
        return Err(Failure::Status(403));
    }
    Ok(renewed)
}
