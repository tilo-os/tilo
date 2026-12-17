//! A workspace's model providers on the host: the ready-made providers a
//! page adds by name, the list of models the host asks a provider for with
//! the key it keeps, and the model each kind of work runs on.
//!
//! The store is the one [`crate::person_settings`] keeps: the workspace's
//! model configuration and vault ([`Workspaces::workspace_root`]), reached as
//! the workspace's policy says ([`Store::MODELS`]). Here is what changes it
//! for a page, and the outbound requests made for it: a provider's own list of
//! models, asked by the host because only it holds the key, and the Hugging
//! Face searches and downloads this computer's model manager runs, each
//! handed the key of the workspace's local provider for that request alone
//! ([`local_hub`]).
//!
//! A member names a provider's address, so the host calls an address a
//! person typed. Unless its operator lets it call its own network
//! ([`Workspaces::call_private_model_addresses`], the one leave the model
//! call itself reads), it keeps and asks only https addresses on the
//! internet, checked again at the lookup the connection dials, and it
//! follows no redirect.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_provider_config::presets::{Authentication, Preset};
use agent_provider_config::protocol::{ModelError, ModelRequest, ModelResponse};
use agent_provider_config::{
    AgentModel, EndpointLocation, Interaction, ModelDescriptor, ProviderConfig, ProviderProfile,
    capabilities, transform,
};
use serde_json::Value;
use tilo_action_services::workspace_invocations::Spend;
use tilo_actions::remote::{ActionCallError, Caller, InvokeRequest};
use tilo_net::proxy::host::{
    Destinations, Lookup, check_destination, guarded_client, system_lookup,
};
use tilo_resource::Effect as _;
use tilo_user_identity::DeviceCert;
use tilo_workspace_records::models::{
    self as model_providers, AddProvider, ListedModels, ListingProblem, ModelProviders,
    ModelsAction, ProviderView, SetKey,
};

use crate::model_answers::Models;
use crate::person_settings::{
    ProviderKeys, add_provider, answer, argument, inspect_model_request_limits,
    keep_local_models_shown, provider_config, providers, providers_of, remove_key, remove_provider,
    save_provider_config, set_assignment, set_enabled, set_key, set_model_capabilities,
    set_model_request_limits, update_provider, view_of,
};
use tilo_workspace_service::workspaces::workspace_stores::Store;

/// The most of a provider's list of models read.
const MAX_MODEL_LIST_BYTES: usize = 2 * 1024 * 1024;
/// How long a provider may take to list its models.
const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(20);
/// The longest a window's turn of the person's model may take.
const TURN_TIMEOUT: Duration = Duration::from_secs(120);
/// The longest id a model named by hand has.
const MAX_MODEL_ID_BYTES: usize = 256;

/// What the host calls for a person's providers, and how it looks a name
/// up.
#[derive(Clone)]
pub(super) struct Reach {
    pub(super) destinations: Destinations,
    lookup: Lookup,
}

impl Reach {
    /// What a server with `models` calls: https addresses on the internet,
    /// and its own network too where its operator lets it.
    pub(super) fn of(models: &Models) -> Self {
        Self {
            destinations: if models.private_addresses() {
                Destinations::Any
            } else {
                Destinations::Public
            },
            lookup: system_lookup(),
        }
    }
}

impl crate::PersonServices {
    /// The providers `workspace` (its id) keeps, as `models` reads them to the apps this host
    /// serves: the same list [`model_providers::LIST`] answers, and no key in it.
    #[must_use]
    pub fn models_reading(&self, workspace: &str) -> Value {
        let root = self.workspace_root(workspace);
        serde_json::to_value(self.providers_on_host(&root, &provider_config(&root)))
            .unwrap_or(Value::Null)
    }

    fn providers_on_host(&self, root: &Path, config: &ProviderConfig) -> ModelProviders {
        let host = &self.inner.models;
        providers_of(
            root,
            config,
            host.on_a_computer() && host.private_addresses(),
        )
    }

    /// What this host keeps and asks for its workspaces' providers: https
    /// addresses on the internet, and its own network too where its
    /// operator lets it call there.
    pub(super) fn model_reach(&self) -> Reach {
        Reach::of(&self.inner.models)
    }

    /// Answer a [`model_providers::PROVIDER`] request.
    pub(super) async fn model_providers_invoke(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        certificate: Option<&DeviceCert>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let action = request.target.address.action.as_str();
        // What the action is, as its declaration states it: asking a model, a search or a
        // model's description reads with the key the workspace keeps.
        let effect = model_providers::declaration(action)
            .map_or(tilo_action_types::ActionKind::Undoable, |decl| {
                decl.action_kind
            });
        let reach = self
            .reaching_allowed(
                (workspace_id, caller, certificate),
                Store::MODELS,
                action,
                effect,
                request,
            )
            .await?;
        if action == model_providers::ASK {
            let asked: ModelRequest = argument(request, "a model request")?;
            return self
                .ask_workspace_model(
                    reach.workspace,
                    &asked,
                    &mut |_| {},
                    Some(&request.invocation),
                )
                .await;
        }
        let asked = asked_of(request)?;
        let here = reach.workspace.to_string();
        let root = self.workspace_root(&here);
        let person = reach.person;
        let by = reach.by();
        let keys = ProviderKeys::of(self.vault_for(&here, &reach.acting).serving(request), &by);
        let reach = self.model_reach();
        match asked {
            // Hugging Face searches and downloads go to this computer's model manager, which
            // holds no key of its own: the workspace's local model provider key goes with each.
            ModelsAction::SearchHubModels { query, format } => answer(&Ok(local_hub::search(
                (keys, &root),
                &query,
                format.as_deref(),
            )
            .await)),
            ModelsAction::ShowHubModel { model } => {
                answer(&Ok(local_hub::show((keys, &root), &model).await))
            }
            ModelsAction::InstallHubModel { .. } => {
                answer(&local_hub::ask((keys, &root), asked).await)
            }
            // What this computer's model manager keeps, and the changes to it: the manager is
            // the computer's, and a workspace kept elsewhere runs none.
            local @ (ModelsAction::LocalModels
            | ModelsAction::InstallLocalModel { .. }
            | ModelsAction::StartLocalModel { .. }
            | ModelsAction::StopLocalModel { .. }
            | ModelsAction::RemoveLocalModel { .. }
            | ModelsAction::StageAccelerator) => self.on_local_models(local, &root).await,
            // Listing the providers changes nothing, so the person's settings are not said to
            // have changed by it, and neither does a sign-in until it is granted.
            ModelsAction::List => answer(&Ok(self.models_listing(&here).await)),
            ModelsAction::BeginSignIn {
                using,
                service,
                project,
                model,
            } => {
                let service =
                    match sign_in::Service::from_slug(service.as_deref().unwrap_or_default()) {
                        Ok(service) => service,
                        Err(reason) => return Err(ActionCallError::Refused { reason }),
                    };
                let asked = sign_in::Asked {
                    service,
                    using: using.unwrap_or_default(),
                    project: project.unwrap_or_default(),
                    model: model.unwrap_or_default(),
                };
                answer(
                    &self
                        .begin_model_sign_in((person, &here), asked, reach, Some(request.clone()))
                        .await,
                )
            }
            ModelsAction::WaitSignIn { sign_in } => {
                answer(&self.wait_model_sign_in(person, &sign_in).await)
            }
            ModelsAction::CancelSignIn { sign_in } => {
                self.cancel_model_sign_in(person, &sign_in);
                answer(&Ok(()))
            }
            changing => {
                // The device that asks, as the connection's certificate names it: what a model
                // it serves is registered under.
                let served_by = certificate.map(|cert| {
                    (
                        hex::encode(cert.device_public_key),
                        cert.device_label.clone(),
                    )
                });
                let changed = self
                    .model_providers_changed(changing, &here, &root, keys, reach, served_by)
                    .await;
                if changed.is_ok() {
                    self.person_settings_changed();
                }
                changed
            }
        }
    }

    /// The workspace `here`'s providers as a page reads them, each sign-in saying the account
    /// it is signed in as: the name kept beside its grant, read without releasing the secret.
    async fn models_listing(&self, here: &str) -> model_providers::ModelProviders {
        let root = self.workspace_root(here);
        let config = provider_config(&root);
        let mut shown = self.providers_on_host(&root, &config);
        let names = ProviderKeys::of(self.vault_at(here), "");
        for provider in &mut shown.providers {
            // A device that serves a model says whether this host reaches it now: a model on
            // an offline device is unavailable, and the page says so under the provider.
            if let Some(served) = &mut provider.served_by
                && let Some(profile) = config
                    .profiles
                    .iter()
                    .find(|profile| profile.id == provider.id)
            {
                served.online = profile
                    .device
                    .as_deref()
                    .and_then(|device| {
                        let bytes = tilo_failure::ignored!(
                            "a device provider's key is unreadable, so its model shows unreachable",
                            hex::decode(device).ok()
                        )?;
                        tilo_failure::ignored!(
                            "a device provider's key is no device's, so its model shows unreachable",
                            <[u8; 32]>::try_from(bytes.as_slice()).ok()
                        )
                    })
                    .is_some_and(|device| self.workspaces.action_service().reach(device).is_some());
            }
            if !provider.signs_in {
                continue;
            }
            if let Some(profile) = config
                .profiles
                .iter()
                .find(|profile| profile.id == provider.id)
            {
                provider.account = names.account(profile).await;
            }
        }
        shown
    }

    /// A [`model_providers::LOCAL_MODELS`] read or a change to this computer's models: the
    /// reading is kept where the workspace's own is, so each member reads what the manager said,
    /// and a change that removed a model takes the workspace's provider at its address too.
    async fn on_local_models(
        &self,
        asked: ModelsAction,
        root: &Path,
    ) -> Result<Value, ActionCallError> {
        if matches!(asked, ModelsAction::LocalModels) {
            let shown = local_hub::models().await;
            let at = root.to_owned();
            let kept = shown.clone();
            match tokio::task::spawn_blocking(move || keep_local_models_shown(&at, &kept)).await {
                Ok(Ok(())) => self.person_settings_changed(),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "this computer's models are not in the reading");
                }
                Err(error) => {
                    tracing::warn!(%error, "this computer's models are not in the reading");
                }
            }
            return answer(&Ok(shown));
        }
        let removing = match &asked {
            ModelsAction::RemoveLocalModel { model } => Some(model.clone()),
            _ => None,
        };
        let served_at = match removing {
            Some(model) => local_hub::models()
                .await
                .models
                .into_iter()
                .find(|shown| shown.id == model)
                .map(|shown| shown.phase.endpoint),
            None => None,
        };
        let done = local_hub::run(&asked).await;
        if done.is_ok() {
            if let Some(endpoint) = served_at.filter(|endpoint| !endpoint.is_empty()) {
                forget_local_provider(root, &endpoint);
            }
            self.person_settings_changed();
        }
        answer(&done)
    }

    /// The [`model_providers::PROVIDER`] action `asked` that changes `workspace`'s providers
    /// under `root`, or their keys, made with `keys` and the `reach` the policy allowed.
    async fn model_providers_changed(
        &self,
        asked: ModelsAction,
        here: &str,
        root: &Path,
        keys: ProviderKeys<'_>,
        reach: Reach,
        served_by: Option<(String, String)>,
    ) -> Result<Value, ActionCallError> {
        match asked {
            ModelsAction::AddProvider {
                name,
                protocol,
                endpoint,
                headers,
            } => {
                let adding = AddProvider {
                    name,
                    protocol,
                    endpoint,
                    headers: headers.unwrap_or_default(),
                };
                answer(&add_provider(root, &adding, reach.destinations))
            }
            ModelsAction::UpdateProvider {
                provider,
                name,
                protocol,
                endpoint,
                headers,
            } => {
                let changing = model_providers::UpdateProvider {
                    provider,
                    name,
                    protocol,
                    endpoint,
                    headers,
                };
                answer(&update_provider(root, &changing, reach.destinations))
            }
            ModelsAction::AddPreset { preset } => answer(&add_preset(root, &preset)),
            ModelsAction::SetEnabled { provider, enabled } => {
                answer(&set_enabled(root, &provider, enabled))
            }
            ModelsAction::SetKey { provider, key } => {
                let setting = SetKey { provider, key };
                answer(&take_key((keys, root), setting, None, &reach).await)
            }
            ModelsAction::RemoveKey { provider } => {
                answer(&remove_key((keys, root), &provider).await)
            }
            ModelsAction::RemoveProvider { provider } => {
                answer(&remove_provider((keys, root), &provider).await)
            }
            ModelsAction::RefreshModels { provider } => {
                answer(&refresh_models((keys, root), &provider, &reach).await)
            }
            ModelsAction::AddModel { provider, model } => {
                answer(&add_model(root, &provider, &model))
            }
            ModelsAction::SetDefault { provider, model } => {
                answer(&set_default(root, &provider, &model))
            }
            ModelsAction::SetAssignment {
                kind,
                provider,
                model,
            } => answer(&set_assignment(root, &kind, (provider, model))),
            ModelsAction::SetAssignments {
                kinds,
                provider,
                model,
            } => answer(&set_assignments(root, &kinds, (provider, model))),
            ModelsAction::SetReasoning { provider, effort } => {
                answer(&set_reasoning(root, &provider, effort.as_deref()))
            }
            ModelsAction::LinkThisComputer { computer } => {
                self.link_from_this_computer(here, computer.as_ref(), served_by.as_ref())
                    .map_err(|reason| ActionCallError::Refused { reason })?;
                // The answer is the listing the page reads, so the device that serves the model
                // says at once whether this host reaches it now.
                answer(&Ok(self.models_listing(here).await))
            }
            ModelsAction::InspectModelRequestLimits { provider, model } => {
                answer(&inspect_model_request_limits(root, &provider, &model))
            }
            limits @ (ModelsAction::SetModelRequestLimits { .. }
            | ModelsAction::SetModelCapabilities { .. }) => answer(&change_one_model(limits, root)),
            ModelsAction::UseLocalModel { model } => {
                if !self.inner.models.on_a_computer() {
                    return Err(ActionCallError::Refused {
                        reason: "Only a computer of yours offers its own model: this workspace is kept elsewhere".to_owned(),
                    });
                }
                answer(&use_local_model(root, &model).await)
            }
            // A key named by its vault item is a use of the vault, answered there.
            _ => Err(ActionCallError::UnknownAction),
        }
    }
}

/// A change to one model's limits or what it can do, answered as its provider stands.
fn change_one_model(
    asked: ModelsAction,
    root: &Path,
) -> Result<model_providers::ProviderView, String> {
    match asked {
        ModelsAction::SetModelRequestLimits {
            provider,
            model,
            max_output_tokens,
            runtime_context_tokens,
            plan_timeout_ms,
        } => set_model_request_limits(
            root,
            &provider,
            &model,
            (max_output_tokens, runtime_context_tokens, plan_timeout_ms),
        ),
        ModelsAction::SetModelCapabilities {
            provider,
            model,
            vision,
            tool_calling,
        } => set_model_capabilities(root, &provider, &model, (vision, tool_calling)),
        _ => Err("That action changes no provider".to_owned()),
    }
}

/// The action `request` asks of the providers, its arguments read as the action declares them.
/// A refusal names the argument that does not read, never what it held: it may be a key.
fn asked_of(request: &InvokeRequest) -> Result<ModelsAction, ActionCallError> {
    let arguments = match &request.argument {
        tilo_actions::remote::InvokeArgument::Json(arguments) => arguments.clone(),
        _ => serde_json::Map::new(),
    };
    ModelsAction::decode(&request.target.address.action, &arguments).map_err(|error| match error {
        tilo_resource::EffectDecodeError::Unknown(_) => ActionCallError::UnknownAction,
        tilo_resource::EffectDecodeError::Argument { name, .. } => {
            ActionCallError::invalid_request(format!("The `{name}` argument is not readable"))
        }
        other => ActionCallError::invalid_request(other.to_string()),
    })
}

impl crate::PersonServices {
    /// [`model_providers::LINK_THIS_COMPUTER`] in `workspace`: this computer's Agent models
    /// choice, read from its own settings, made the workspace's. Where the workspace is kept on
    /// another device, `computer` is the choice the person's session on this device sent, and
    /// `served_by` names this device by its key: the providers join the workspace's as this
    /// device's, and every call to them goes over its connection.
    fn link_from_this_computer(
        &self,
        workspace: &str,
        computer: Option<&tilo_workspace_records::models::ComputerChoice>,
        served_by: Option<&(String, String)>,
    ) -> Result<(), String> {
        let here = self.workspaces.device_cert().device_public_key;
        let asking = served_by.filter(|(key, _)| {
            let key = tilo_failure::ignored!(
                "a connection's device key is unreadable, so it asks no model as a device",
                hex::decode(key).ok()
            );
            let key = key.and_then(|key| {
                tilo_failure::ignored!(
                    "a connection's device key is no device's, so it asks no model as a device",
                    <[u8; 32]>::try_from(key.as_slice()).ok()
                )
            });
            key != Some(here)
        });
        if let (Some(computer), Some((key, label))) = (computer, asking) {
            // A host that keeps the workspace elsewhere keeps this device's model under its key
            // and asks the device for every call.
            crate::this_computer::serve_choice(
                &self.workspace_root(workspace),
                (key, label),
                computer,
            )?;
            self.person_settings_changed();
            return Ok(());
        }
        if !self.inner.models.on_a_computer() {
            return Err(
                "Only a computer of yours links its own models; this workspace is kept elsewhere"
                    .into(),
            );
        }
        self.link_this_computer(
            workspace,
            &ProviderConfig::load(),
            crate::this_computer::Linking::Chosen,
        )?;
        Ok(())
    }

    /// One turn of the workspace's model, for a window that has no model
    /// service of its own (a page): the model the workspace chose for a
    /// request, asked with the key its vault keeps for its provider, as every
    /// model call this host makes in it is. The answer is the turn or the
    /// reason there is none, as a model failure the window shows. One
    /// [`model_providers::ASK`] of `caller`, its answer's stream events told to
    /// `events` as the model writes them.
    pub(super) async fn ask_streamed(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        certificate: Option<&DeviceCert>,
        request: &InvokeRequest,
        events: crate::model_answers::Events<'_>,
    ) -> Result<Value, ActionCallError> {
        let reach = self
            .reaching_allowed(
                (workspace_id, caller, certificate),
                Store::MODELS,
                model_providers::ASK,
                tilo_action_types::ActionKind::Read,
                request,
            )
            .await?;
        let asked: ModelRequest = argument(request, "a model request")?;
        self.ask_workspace_model(reach.workspace, &asked, events, Some(&request.invocation))
            .await
    }

    /// Answer one [`model_providers::ASK`], recording what it cost on the invocation `invocation`
    /// that made it: the provider and model that answered, the tokens it counted and the
    /// millionths of the currency it spent.
    async fn ask_workspace_model(
        &self,
        workspace: collab_types::WorkspaceId,
        asked: &ModelRequest,
        events: crate::model_answers::Events<'_>,
        invocation: Option<&tilo_actions::InvocationId>,
    ) -> Result<Value, ActionCallError> {
        let model = self.workspace_model(workspace, Interaction::Request);
        let now = tilo_clock::now();
        let deadline = now.checked_add(TURN_TIMEOUT).unwrap_or(now);
        let answered = model
            .answer(asked, deadline, events)
            .await
            .map_err(|refusal| refusal.model_error());
        if let (Ok(answer), Some(records), Some(invocation)) =
            (&answered, self.inner.invocations.get(), invocation)
        {
            records.note_spend(
                invocation,
                Spend {
                    provider: Some(answer.linked.provider.clone()),
                    model: Some(answer.linked.model.id.clone()),
                    input_tokens: answer.response.usage.input_tokens,
                    output_tokens: answer.response.usage.output_tokens,
                    cost_micros: answer.response.cost_micros,
                },
            );
        }
        let answered: Result<ModelResponse, ModelError> = answered.map(|answer| answer.response);
        serde_json::to_value(answered).map_err(|error| ActionCallError::Refused {
            reason: error.to_string(),
        })
    }
}

fn not_kept() -> String {
    "That provider is not kept here".to_owned()
}

mod local_hub;
mod openai;
mod sign_in;
pub(super) use openai::Grant;
pub use openai::OpenAiSignIn;
pub(super) use sign_in::SignIns;

/// Where a provider at `endpoint` is, when this host keeps one there: an
/// https address on the internet, or with [`Destinations::Any`] one on the
/// host's own network too, which alone is reached without TLS.
pub(super) fn kept_location(
    endpoint: &str,
    destinations: Destinations,
) -> Result<EndpointLocation, String> {
    let not_a_url = || "A provider's endpoint is a URL".to_owned();
    let url = tilo_net::Url::parse(endpoint).map_err(|_| not_a_url())?;
    let location = EndpointLocation::of_endpoint(endpoint).ok_or_else(not_a_url)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(not_a_url());
    }
    let tls = url.scheme() == "https";
    let allowed = match destinations {
        Destinations::Public => {
            tls && location == EndpointLocation::Hosted
                && check_destination(&url, destinations).is_ok()
        }
        Destinations::Any => tls || location != EndpointLocation::Hosted,
    };
    if allowed {
        Ok(location)
    } else {
        Err("A provider's endpoint is an https address on the internet".to_owned())
    }
}

/// Whether a host adds `preset` by name: a hosted provider that takes an API
/// key at an address of its own. A sign-in runs on a device, a local server
/// is on one, and an endpoint with a part to fill in is typed.
fn added_by_name(preset: &Preset) -> bool {
    preset.authentication() == Authentication::ApiKey
        && preset.location() == EndpointLocation::Hosted
        && !preset.endpoint_editable()
}

fn add_preset(root: &Path, preset: &str) -> Result<ProviderView, String> {
    let preset = Preset::from_slug(preset.trim())
        .filter(added_by_name)
        .ok_or_else(|| "That provider is not one this host adds by name".to_owned())?;
    let profile = preset.profile();
    let mut config = provider_config(root);
    let view = view_of(&profile);
    config.profiles.push(profile);
    save_provider_config(root, &config)?;
    Ok(view)
}

/// [`model_providers::USE_LOCAL_MODEL`]: the running local model `model`, as a provider of this
/// workspace at the address this computer serves it at, and the model work runs on. A model
/// that is installed but not running has no address to ask, so it is refused until it starts.
async fn use_local_model(
    root: &Path,
    model: &str,
) -> Result<model_providers::ModelProviders, String> {
    let shown = local_hub::models().await;
    if !shown.available {
        return Err(shown.problem.unwrap_or_else(|| {
            "This computer runs no model service, so it has no model to offer".to_owned()
        }));
    }
    let found = shown
        .models
        .iter()
        .find(|shown| shown.id == model)
        .ok_or_else(|| "That model is not one this computer runs".to_owned())?;
    if found.phase.state != "ready" || !found.phase.running || found.phase.endpoint.is_empty() {
        return Err(
            "Start the model first: the workspace asks it at the address it serves".to_owned(),
        );
    }
    let endpoint = found.phase.endpoint.trim_end_matches('/').to_owned();
    let mut config = provider_config(root);
    let mut profile = config
        .profiles
        .iter()
        .find(|profile| {
            profile.sign_in.is_none() && profile.endpoint.trim_end_matches('/') == endpoint
        })
        .cloned()
        .unwrap_or_else(ProviderProfile::local_vllm);
    profile.label.clone_from(&found.name);
    profile.protocol = agent_provider_config::ProviderProtocol::OpenAiCompatible;
    profile.endpoint.clone_from(&found.phase.endpoint);
    profile.location = EndpointLocation::ThisDevice;
    profile.credential = None;
    profile.sign_in = None;
    profile.enabled = true;
    profile.models = vec![ModelDescriptor {
        label: found.name.clone(),
        revision: Some(found.revision.clone()),
        vision: found.vision,
        tool_calling: true,
        ..ModelDescriptor::new(found.id.clone())
    }];
    profile.default_model = Some(found.id.clone());
    config.profiles.retain(|kept| kept.id != profile.id);
    config.default_profile = Some(profile.id.clone());
    config.profiles.push(profile);
    save_provider_config(root, &config)?;
    Ok(providers(root))
}

/// The workspace's provider at `endpoint`, gone: the model there was removed, so nothing is
/// asked at an address that serves nothing. Work assigned to it follows the default again.
fn forget_local_provider(root: &Path, endpoint: &str) {
    let mut config = provider_config(root);
    let gone: Vec<String> = config
        .profiles
        .iter()
        .filter(|profile| {
            profile.sign_in.is_none()
                && profile.endpoint.trim_end_matches('/') == endpoint.trim_end_matches('/')
        })
        .map(|profile| profile.id.clone())
        .collect();
    if gone.is_empty() {
        return;
    }
    config
        .profiles
        .retain(|profile| !gone.contains(&profile.id));
    if config
        .default_profile
        .as_ref()
        .is_some_and(|default| gone.contains(default))
    {
        config.default_profile = None;
    }
    config
        .interaction_models
        .retain(|_, chosen| !gone.contains(&chosen.profile));
    if let Err(error) = save_provider_config(root, &config) {
        tracing::warn!(%error, "a removed local model's provider stays in the workspace's models");
    }
}

/// What a provider says of a key it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    /// It answered the request that carried the key.
    Takes,
    /// It turned the key away, or no request can carry the key.
    Refuses,
    /// Nothing there says of a key: the provider lists no models, or this
    /// server does not call its address.
    Nothing,
    /// It could not be asked now: it did not answer, or answered neither
    /// yes nor no.
    NotNow,
}

/// Keep `setting`'s key for its provider: what [`model_providers::SET_KEY`]
/// and [`model_providers::SET_KEY_FROM_ITEM`] do with the key they are handed.
///
/// The provider is asked about a new key first ([`asked_about`]), and a key
/// it turns away is never kept: the person is told so, and a key kept
/// before stays in use. A key kept already also stays when the provider
/// cannot be asked about the new one now. A first key the provider cannot
/// be asked about now is kept, since no key is lost by it, and the
/// provider's list of models says of it once it answers
/// ([`refresh_models`]). Where nothing at the provider says of a key the
/// new one is kept as typed, since nothing else could ever replace a key
/// there. No refusal carries a key.
pub(super) async fn take_key(
    (keys, root): (ProviderKeys<'_>, &Path),
    setting: SetKey,
    kept_as: Option<&tilo_workspace_records::vault::ItemRef>,
    reach: &Reach,
) -> Result<ProviderView, String> {
    let profile = provider_config(root)
        .profiles
        .into_iter()
        .find(|profile| profile.id == setting.provider)
        .ok_or_else(not_kept)?;
    if profile.sign_in.is_some() {
        return Err(format!(
            "{} is signed in to, not reached with a key.",
            profile.display_label()
        ));
    }
    let kept = keys.get(&profile).await?;
    let replacing = kept.is_some();
    // The kept key typed again replaces nothing and asks nobody. The two
    // are compared by their hashes, which compare in constant time.
    let new = !setting.key.trim().is_empty()
        && kept.is_none_or(|kept| {
            blake3::hash(kept.as_bytes()) != blake3::hash(setting.key.as_bytes())
        });
    let mut prelisted: Option<Vec<ModelDescriptor>> = None;
    let mut verified_taken = false;
    if new {
        let name = profile.display_label();
        let still = if replacing {
            " The key kept before is still in use."
        } else {
            ""
        };
        let (said, models) = check_key(&profile, &setting.key, reach).await;
        match said {
            Said::Takes => {
                verified_taken = true;
                prelisted = models;
            }
            Said::Nothing => {}
            Said::NotNow if !replacing => {}
            Said::Refuses => return Err(format!("{name} did not accept this key.{still}")),
            Said::NotNow => {
                return Err(format!(
                    "{name} could not be asked about this key now.{still}"
                ));
            }
        }
    }
    let key_for_listing = zeroize::Zeroizing::new(setting.key.trim().to_owned());
    let saved = set_key((keys, root), setting, kept_as).await?;
    let listed = if let Some(models) = prelisted.filter(|m| !m.is_empty()) {
        Some(models)
    } else if verified_taken
        && key_question(&profile) != transform::models_url(&profile)
        && !key_for_listing.is_empty()
    {
        tilo_failure::ignored!(
            "the key was accepted and saved; an unavailable initial model list can be refreshed later",
            listing(&profile, Some(key_for_listing.as_str()), reach).await
        )
        .ok()
        .filter(|m| !m.is_empty())
    } else {
        None
    };
    if let Some(models) = listed {
        return sign_in::keep_listed_additive(root, &profile.id, models);
    }
    Ok(saved)
}

/// Where `profile`'s provider is asked with a key so that its answer says of
/// the key: its list of models, which the linking asks for too. `OpenRouter`
/// lists its models to anyone, key or none, and says of a key at an address
/// of its own.
fn key_question(profile: &ProviderProfile) -> Option<String> {
    let base = profile.endpoint.trim_end_matches('/');
    if base == Preset::OPENROUTER.endpoint() {
        return Some(format!("{base}/key"));
    }
    transform::models_url(profile)
}

/// What `profile`'s provider says of `key`, asked once at [`key_question`],
/// also returning the parsed model list when [`key_question`] is the provider's
/// models endpoint so a single request validates the key and loads models.
async fn check_key(
    profile: &ProviderProfile,
    key: &str,
    reach: &Reach,
) -> (Said, Option<Vec<ModelDescriptor>>) {
    let Some(url) = key_question(profile) else {
        return (Said::Nothing, None);
    };
    let is_models_endpoint = transform::models_url(profile).as_deref() == Some(url.as_str());
    let (status, body) = match asked(profile, &url, Some(key), reach, is_models_endpoint).await {
        Ok(reply) => reply,
        Err(ListingProblem::KeyRefused) => return (Said::Refuses, None),
        Err(ListingProblem::Unreachable | ListingProblem::Unreadable) => {
            return (Said::NotNow, None);
        }
        Err(ListingProblem::NoKey | ListingProblem::NoList | ListingProblem::NotAllowed) => {
            return (Said::Nothing, None);
        }
    };
    match status {
        200..=299 => {
            let models = if is_models_endpoint && !body.is_empty() {
                tilo_failure::ignored!(
                    "key validation succeeded; an unreadable model list can be refreshed later",
                    transform::parse_models(&String::from_utf8_lossy(&body))
                )
                .ok()
            } else {
                None
            };
            (Said::Takes, models)
        }
        // Google answers 400 to a key it does not know.
        400 | 401 | 403 => (Said::Refuses, None),
        404 | 405 => (Said::Nothing, None),
        _ => (Said::NotNow, None),
    }
}

/// What `profile`'s provider says of `key`, asked once at
/// [`key_question`].
#[cfg(test)]
async fn asked_about(profile: &ProviderProfile, key: &str, reach: &Reach) -> Said {
    check_key(profile, key, reach).await.0
}

/// Choose a sensible default model from `profile`'s dynamically loaded list,
/// preferring the provider's recommended chat models over raw alphabetical order.
pub(super) fn pick_default_model(profile: &ProviderProfile) -> Option<String> {
    let pairs: Vec<(String, String)> = profile
        .models
        .iter()
        .map(|m| (m.id.clone(), m.label.clone()))
        .collect();
    agent_provider_config::presets::recommended_model_ids(&profile.endpoint, &pairs)
        .into_iter()
        .next()
        .or_else(|| {
            agent_provider_config::presets::recommended_model_ids(&profile.label, &pairs)
                .into_iter()
                .next()
        })
        .or_else(|| profile.models.first().map(|m| m.id.clone()))
}

/// Ask `provider` for its models with the key kept for it, and keep the
/// list it answers. A list that cannot be read is an answer too: it says
/// why, and what was kept stays.
async fn refresh_models(
    (keys, root): (ProviderKeys<'_>, &Path),
    provider: &str,
    reach: &Reach,
) -> Result<ListedModels, String> {
    let profile = provider_config(root)
        .profiles
        .into_iter()
        .find(|profile| profile.id == provider)
        .ok_or_else(not_kept)?;
    let mut key = keys.get(&profile).await?;
    // A signed-in account's models are asked for with its access token.
    if profile.sign_in.is_some() {
        key = key
            .and_then(|kept| Grant::read(&kept))
            .map(|grant| grant.access());
    }
    let listed = match listing(&profile, key.as_deref().map(String::as_str), reach).await {
        Ok(listed) => listed,
        Err(problem) => {
            return Ok(ListedModels {
                provider: view_of(&profile),
                problem: Some(problem),
            });
        }
    };
    drop(key);
    // The provider took its time: the list goes into the configuration as
    // it is now.
    let mut config = provider_config(root);
    let chosen = chosen_models(&config, provider);
    let kept = config
        .profiles
        .iter_mut()
        .find(|profile| profile.id == provider)
        .ok_or_else(not_kept)?;
    kept.models = merged(std::mem::take(&mut kept.models), listed, &chosen);
    if kept.default_model.is_none() {
        kept.default_model = pick_default_model(kept);
    }
    let kept = kept.clone();
    if config.default_profile.is_none() && kept.enabled && kept.default_model.is_some() {
        config.default_profile = Some(kept.id.clone());
    }
    save_provider_config(root, &config)?;
    Ok(ListedModels {
        provider: view_of(&kept),
        problem: None,
    })
}

/// The models of `provider` a choice names: its default, and what a kind of
/// work or an agent runs on.
fn chosen_models(config: &ProviderConfig, provider: &str) -> BTreeSet<String> {
    let default = config
        .profiles
        .iter()
        .find(|profile| profile.id == provider)
        .and_then(|profile| profile.default_model.clone());
    config
        .interaction_models
        .values()
        .chain(config.agent_models.values())
        .filter(|chosen| chosen.profile == provider)
        .map(|chosen| chosen.model.clone())
        .chain(default)
        .collect()
}

/// The models a provider lists now. One kept before keeps what was set on
/// it, and one a choice names stays though the list dropped it: a choice
/// never turns into another model unasked, and the provider's own refusal
/// names a model it retired.
fn merged(
    before: Vec<ModelDescriptor>,
    listed: Vec<ModelDescriptor>,
    chosen: &BTreeSet<String>,
) -> Vec<ModelDescriptor> {
    let mut models: Vec<ModelDescriptor> = listed
        .into_iter()
        .map(|model| {
            let Some(stored) = before.iter().find(|stored| stored.id == model.id) else {
                return model;
            };
            let mut stored = stored.clone();
            capabilities::refresh(&mut stored, &model);
            stored.label = model.label;
            stored
        })
        .collect();
    for stored in before {
        if chosen.contains(&stored.id) && !models.iter().any(|model| model.id == stored.id) {
            models.push(stored);
        }
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models
}

/// The models `profile`'s provider lists, asked with `key`.
async fn listing(
    profile: &ProviderProfile,
    key: Option<&str>,
    reach: &Reach,
) -> Result<Vec<ModelDescriptor>, ListingProblem> {
    let key = key.ok_or(ListingProblem::NoKey)?;
    let url = transform::models_url(profile).ok_or(ListingProblem::NoList)?;
    let (status, body) = asked(profile, &url, Some(key), reach, true).await?;
    match status {
        200..=299 => {}
        401 | 403 => return Err(ListingProblem::KeyRefused),
        404 | 405 => return Err(ListingProblem::NoList),
        _ => return Err(ListingProblem::Unreadable),
    }
    transform::parse_models(&String::from_utf8_lossy(&body)).map_err(|_| ListingProblem::Unreadable)
}

/// What `profile`'s provider answers at `url` to a request that carries
/// `key`: the answer's status, and with `read` the body of an answer that
/// succeeded. Every request this file sends a provider is sent here, and the
/// key goes into that request's own header and nowhere else.
async fn asked(
    profile: &ProviderProfile,
    url: &str,
    key: Option<&str>,
    reach: &Reach,
    read: bool,
) -> Result<(u16, Vec<u8>), ListingProblem> {
    let url = tilo_net::Url::parse(url).map_err(|_| ListingProblem::NotAllowed)?;
    if kept_location(&profile.endpoint, reach.destinations).is_err()
        || check_destination(&url, reach.destinations).is_err()
    {
        return Err(ListingProblem::NotAllowed);
    }
    let headers = transform::profile_headers(profile, key).map_err(|_| ListingProblem::NoKey)?;
    let client =
        guarded_client(reach.destinations, Arc::clone(&reach.lookup)).map_err(|error| {
            tracing::warn!(%error, "no client to ask a model provider with");
            ListingProblem::Unreachable
        })?;
    let mut request = client.get(url).timeout(MODEL_LIST_TIMEOUT);
    for header in headers {
        // A key no header can carry is no key the provider issued.
        let mut value = tilo_net::HeaderValue::from_str(header.value.as_str())
            .map_err(|_| ListingProblem::KeyRefused)?;
        value.set_sensitive(header.secret);
        request = request.header(header.name.as_ref(), value);
    }
    let unreachable = |error: &dyn std::fmt::Display| {
        tracing::info!(provider = %profile.id, %error, "a model provider did not list its models");
        ListingProblem::Unreachable
    };
    // An endpoint a person typed may carry a token of its own: the address
    // stays out of the log.
    let mut response = request
        .send()
        .await
        .map_err(|error| unreachable(&error.without_url()))?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    if !read || !(200..=299).contains(&status) {
        return Ok((status, body));
    }
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| unreachable(&error.without_url()))?
    {
        if body.len().saturating_add(chunk.len()) > MAX_MODEL_LIST_BYTES {
            return Err(ListingProblem::Unreadable);
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, body))
}

/// Name `model` by hand among `provider`'s models, where it lists none.
fn add_model(root: &Path, provider: &str, model: &str) -> Result<ProviderView, String> {
    let id = model.trim();
    if id.is_empty() || id.len() > MAX_MODEL_ID_BYTES || id.contains(char::is_control) {
        return Err("A model is named by its id at the provider".into());
    }
    let mut config = provider_config(root);
    let profile = config
        .profiles
        .iter_mut()
        .find(|profile| profile.id == provider)
        .ok_or_else(not_kept)?;
    if !profile.models.iter().any(|model| model.id == id) {
        profile.models.push(ModelDescriptor::named(id));
        profile.models.sort_by(|a, b| a.id.cmp(&b.id));
    }
    let profile = profile.clone();
    save_provider_config(root, &config)?;
    Ok(view_of(&profile))
}

/// Keep how hard `setting`'s provider is asked to think, or with no level,
/// leave it to the provider again. The level is the person's own to choose:
/// nothing else writes it, and where none is kept the provider is told
/// nothing. A provider is told in the field it takes a level in; one spoken
/// to in a way that has no such field here says so and keeps nothing.
fn set_reasoning(
    root: &Path,
    provider: &str,
    effort: Option<&str>,
) -> Result<ProviderView, String> {
    use agent_provider_config::{REASONING_EFFORTS, ReasoningParam, ReasoningSetting};

    let mut config = provider_config(root);
    let profile = config
        .profiles
        .iter_mut()
        .find(|profile| profile.id == provider)
        .ok_or_else(not_kept)?;
    profile.reasoning = match effort.map(str::trim) {
        None => None,
        Some(effort) => {
            if !REASONING_EFFORTS.contains(&effort) {
                return Err(format!(
                    "A thinking level is one of {}",
                    REASONING_EFFORTS.join(", ")
                ));
            }
            if profile.protocol != agent_provider_config::ProviderProtocol::OpenAiCompatible {
                return Err(
                    "A thinking level cannot be chosen for this provider yet: it is told to OpenAI-compatible providers only"
                        .into(),
                );
            }
            // The field a provider already takes its level in stays; a first
            // choice goes where the provider documents it.
            let router = Preset::OPENROUTER.endpoint().trim_end_matches('/');
            let param = match profile.reasoning.as_ref().map(|kept| kept.param) {
                Some(param) if param != ReasoningParam::Omit => param,
                _ if profile.endpoint.trim().trim_end_matches('/') == router => {
                    ReasoningParam::ReasoningObject
                }
                _ => ReasoningParam::ReasoningEffort,
            };
            Some(ReasoningSetting {
                param,
                effort: effort.to_owned(),
            })
        }
    };
    let profile = profile.clone();
    save_provider_config(root, &config)?;
    Ok(view_of(&profile))
}

/// Run work whose kind names no model on `provider`'s `model`.
fn set_default(root: &Path, provider: &str, model: &str) -> Result<ModelProviders, String> {
    let mut config = provider_config(root);
    let profile = config
        .profiles
        .iter_mut()
        .find(|profile| profile.id == provider)
        .ok_or_else(not_kept)?;
    if !profile.enabled {
        return Err("That provider is not offered to agents".into());
    }
    if !profile.models.iter().any(|offered| offered.id == model) {
        return Err("That provider does not offer this model".into());
    }
    profile.default_model = Some(model.to_owned());
    config.default_profile = Some(provider.to_owned());
    save_provider_config(root, &config)?;
    Ok(providers(root))
}

/// One model for every kind of work `kinds` names, chosen together so they never differ by half
/// a change, or none of them changed: with neither provider nor model, they follow the default
/// again.
fn set_assignments(
    root: &Path,
    kinds: &[String],
    (provider, model): (Option<String>, Option<String>),
) -> Result<ModelProviders, String> {
    if kinds.is_empty() {
        return Err("A model choice names the kinds of work it is for".into());
    }
    let chosen = match (provider, model) {
        (Some(profile), Some(model)) => Some(AgentModel { profile, model }),
        (None, None) => None,
        _ => return Err("A model choice names both a provider and its model".into()),
    };
    let mut config = provider_config(root);
    for kind in kinds {
        let kind =
            Interaction::from_id(kind).ok_or_else(|| "That is not a kind of work".to_owned())?;
        config
            .set_interaction_model(kind, chosen.clone())
            .map_err(str::to_owned)?;
    }
    save_provider_config(root, &config)?;
    Ok(providers(root))
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "in a test these are the assertion, not a hazard"
    )]

    use std::net::IpAddr;

    use test_http::{Reply, Responder};
    use tilo_workspace_records::models::Protocol;

    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::*;
    use crate::VaultAt;

    const KEY: &str = "sk-fake-provider-key";
    const LIST: &str = r#"{"data":[{"id":"small"},{"id":"large","display_name":"Large"}]}"#;

    fn temp_root() -> tempfile::TempDir {
        tempfile::tempdir().expect("a temporary root")
    }

    /// The host's own network reached, as its operator may let it.
    fn any() -> Reach {
        Reach {
            destinations: Destinations::Any,
            lookup: system_lookup(),
        }
    }

    fn public() -> Reach {
        Reach {
            destinations: Destinations::Public,
            lookup: system_lookup(),
        }
    }

    /// A provider that lists two models at `path` to whoever shows `shown`
    /// in `header`, and turns everyone else away.
    fn provider(path: &'static str, header: &'static str, shown: String) -> Responder {
        Responder::handle(move |request| {
            if request.method != "GET" || request.target != path {
                return Some(Reply::status(404));
            }
            if request.header(header) != Some(shown.as_str()) {
                return Some(Reply::status(401).body(r#"{"error":"that key is unknown"}"#));
            }
            Some(
                Reply::status(200)
                    .header("Content-Type", "application/json")
                    .body(LIST),
            )
        })
    }

    /// A provider kept at `endpoint`, by its id.
    fn kept(root: &Path, protocol: Protocol, endpoint: &str, destinations: Destinations) -> String {
        add_provider(
            root,
            &model_providers::AddProvider {
                name: "Fake provider".into(),
                protocol,
                endpoint: endpoint.into(),
                headers: Vec::new(),
            },
            destinations,
        )
        .expect("the provider is added")
        .id
    }

    /// The workspace at `root` with the vault it keeps: one for each root, as each workspace
    /// keeps one of its own.
    pub(crate) fn at(root: &Path) -> (ProviderKeys<'static>, &Path) {
        type Vaults = BTreeMap<PathBuf, &'static crate::vault_at::TestStores>;
        static VAULTS: Mutex<Vaults> = Mutex::new(BTreeMap::new());
        let vault = *VAULTS
            .lock()
            .unwrap()
            .entry(root.to_owned())
            .or_insert_with(|| Box::leak(Box::default()));
        (ProviderKeys::of(VaultAt::Held(vault), ""), root)
    }

    async fn keep_key(root: &Path, provider: &str, key: &str) {
        set_key(
            at(root),
            SetKey {
                provider: provider.into(),
                key: key.into(),
            },
            None,
        )
        .await
        .expect("the key is kept");
    }

    fn ids(provider: &ProviderView) -> Vec<&str> {
        provider
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect()
    }

    /// The four providers a page offers by name are added as the catalogue
    /// says them, whole; what only a device can run is not added here.
    #[test]
    fn a_ready_made_provider_is_added_as_the_catalogue_says_it() {
        let root = temp_root();
        for (slug, name, protocol, endpoint) in [
            (
                "gemini",
                "Google Gemini",
                Protocol::OpenAiCompatible,
                "https://generativelanguage.googleapis.com/v1beta/openai",
            ),
            (
                "anthropic",
                "Anthropic",
                Protocol::Anthropic,
                "https://api.anthropic.com",
            ),
            (
                "openai",
                "OpenAI",
                Protocol::OpenAiCompatible,
                "https://api.openai.com/v1",
            ),
            (
                "openrouter",
                "OpenRouter",
                Protocol::OpenAiCompatible,
                "https://openrouter.ai/api/v1",
            ),
        ] {
            let added =
                add_preset(root.path(), slug).expect("a provider of the catalogue is added");
            assert_eq!(
                (added.name.as_str(), added.protocol, added.endpoint.as_str()),
                (name, protocol, endpoint)
            );
            assert!(!added.configured, "{slug} has no key yet");
        }
        // The catalogue's whole row is kept, so the host's own call speaks
        // to each provider as it wants: where it lists its models, the API
        // its agent turns take.
        let config = provider_config(root.path());
        let named = |name: &str| {
            config
                .profiles
                .iter()
                .find(|profile| profile.label == name)
                .expect("the provider is kept")
        };
        assert_eq!(
            transform::models_url(named("Anthropic")).as_deref(),
            Some("https://api.anthropic.com/v1/models")
        );
        assert_eq!(
            named("OpenAI").openai_api,
            Preset::OPENAI.profile().openai_api
        );
        assert!(named("OpenAI").openai_api.is_some());

        for slug in [
            "chatgpt",
            "ollama",
            "azure-openai",
            "openai-compatible",
            "nowhere",
            "",
        ] {
            let refused = add_preset(root.path(), slug);
            assert!(refused.is_err(), "{slug} is not added by name on a host");
        }
        assert_eq!(providers(root.path()).providers.len(), 4);
    }

    /// A model's requests are capped by hand within what its provider says it takes, and the
    /// cap is taken back: the limits are inspected where they stand, and one that does not fit
    /// is refused with nothing changed.
    #[test]
    fn a_models_requests_are_capped_within_its_context_and_restored() {
        let root = temp_root();
        let added = add_provider(
            root.path(),
            &AddProvider {
                name: "Our server".into(),
                protocol: Protocol::OpenAiCompatible,
                endpoint: "https://models.example.org/v1".into(),
                headers: Vec::new(),
            },
            Destinations::Public,
        )
        .expect("a provider is added");
        let mut config = provider_config(root.path());
        let profile = config
            .profiles
            .iter_mut()
            .find(|profile| profile.id == added.id)
            .unwrap();
        let mut descriptor = ModelDescriptor::new("m");
        descriptor.context_window = Some(8192);
        profile.models.push(descriptor);
        save_provider_config(root.path(), &config).unwrap();

        let capped = set_model_request_limits(
            root.path(),
            &added.id,
            "m",
            (Some(1024), Some(4096), Some(30_000)),
        )
        .expect("the model is capped");
        assert!(capped.models[0].limits_set, "{capped:?}");
        assert_eq!(capped.models[0].max_output_tokens, Some(1024));
        assert_eq!(capped.models[0].runtime_context_tokens, Some(4096));
        assert_eq!(capped.models[0].plan_timeout_ms, Some(30_000));

        let limits = inspect_model_request_limits(root.path(), &added.id, "m").unwrap();
        assert_eq!(limits.context_window, Some(8192));
        assert_eq!(limits.max_output_tokens, Some(1024));
        assert!(limits.set);

        let refused =
            set_model_request_limits(root.path(), &added.id, "m", (Some(1024), Some(9000), None));
        assert!(
            refused.is_err(),
            "a runtime context past the model's own is refused"
        );
        assert_eq!(
            inspect_model_request_limits(root.path(), &added.id, "m")
                .unwrap()
                .runtime_context_tokens,
            Some(4096),
            "the refused cap changed nothing"
        );

        let restored =
            set_model_request_limits(root.path(), &added.id, "m", (None, None, None)).unwrap();
        assert!(!restored.models[0].limits_set, "{restored:?}");
        assert_eq!(restored.models[0].runtime_context_tokens, None);
        assert_eq!(restored.models[0].max_output_tokens, None);
    }

    /// What a model can do is said by hand — it sees images, it does not call tools — and left
    /// to its provider again, where nothing is said of either.
    #[test]
    fn a_models_capabilities_are_set_by_hand_and_left_again() {
        let root = temp_root();
        let added = add_provider(
            root.path(),
            &AddProvider {
                name: "Our server".into(),
                protocol: Protocol::OpenAiCompatible,
                endpoint: "https://models.example.org/v1".into(),
                headers: Vec::new(),
            },
            Destinations::Public,
        )
        .expect("a provider is added");
        let mut config = provider_config(root.path());
        let profile = config
            .profiles
            .iter_mut()
            .find(|profile| profile.id == added.id)
            .unwrap();
        profile.models.push(ModelDescriptor::new("m"));
        save_provider_config(root.path(), &config).unwrap();

        let said = set_model_capabilities(root.path(), &added.id, "m", (Some(true), Some(false)))
            .expect("what it can do is said");
        assert!(said.models[0].vision, "{said:?}");
        assert!(!said.models[0].tool_calling, "it calls no tools");
        assert!(said.models[0].capabilities_from_person);

        let left = set_model_capabilities(root.path(), &added.id, "m", (None, None)).unwrap();
        assert!(!left.models[0].vision);
        assert!(left.models[0].tool_calling, "nothing said reads as tools");
        assert!(!left.models[0].capabilities_from_person);
    }

    /// A provider a person added is changed afterwards: its name, the API it is spoken to and
    /// the address it is asked at. An address this host does not call is refused and the
    /// provider stays as it was, and one this workspace does not keep cannot be changed.
    #[test]
    fn a_provider_is_changed_after_it_is_added() {
        let root = temp_root();
        let added = add_provider(
            root.path(),
            &AddProvider {
                name: "My server".into(),
                protocol: Protocol::OpenAiCompatible,
                endpoint: "https://models.example.org/v1".into(),
                headers: Vec::new(),
            },
            Destinations::Public,
        )
        .expect("a provider is added");
        let changing = model_providers::UpdateProvider {
            provider: added.id.clone(),
            name: "Our server".into(),
            protocol: Protocol::Anthropic,
            endpoint: "https://models.example.net".into(),
            headers: None,
        };
        let changed =
            update_provider(root.path(), &changing, Destinations::Public).expect("it is changed");
        assert_eq!(changed.id, added.id);
        assert_eq!(changed.name, "Our server");
        assert_eq!(changed.protocol, Protocol::Anthropic);
        assert_eq!(changed.endpoint, "https://models.example.net");
        let read = providers(root.path());
        assert_eq!(read.providers.len(), 1);
        assert_eq!(read.providers[0].name, "Our server");

        let refused = model_providers::UpdateProvider {
            endpoint: "http://127.0.0.1:8080/v1".into(),
            ..changing.clone()
        };
        assert!(
            update_provider(root.path(), &refused, Destinations::Public).is_err(),
            "an address off the internet is not a provider's here"
        );
        assert_eq!(
            providers(root.path()).providers[0].endpoint,
            "https://models.example.net"
        );
        let missing = model_providers::UpdateProvider {
            provider: "gone".into(),
            ..changing
        };
        assert!(update_provider(root.path(), &missing, Destinations::Public).is_err());
    }

    /// The host asks an OpenAI-compatible provider for its models with the
    /// key it keeps, and keeps the list. The key goes to the provider and
    /// into no answer.
    #[tokio::test]
    async fn the_host_asks_a_provider_for_its_models_with_the_key_it_keeps() {
        let root = temp_root();
        let fake = provider("/v1/models", "authorization", format!("Bearer {KEY}"));
        let id = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &format!("{}/v1", fake.url()),
            Destinations::Any,
        );
        keep_key(root.path(), &id, KEY).await;

        let listed = refresh_models(at(root.path()), &id, &any())
            .await
            .expect("the provider is kept here");
        assert_eq!(listed.problem, None);
        assert_eq!(ids(&listed.provider), ["large", "small"]);
        assert_eq!(listed.provider.models[0].label, "Large");
        let asked = fake.next_request();
        assert_eq!(
            asked.header("authorization"),
            Some(format!("Bearer {KEY}").as_str())
        );
        let answered = serde_json::to_string(&listed).unwrap();
        assert!(!answered.contains(KEY), "{answered}");

        // The list is kept: a reading has it, and asks the provider nothing.
        let read = providers(root.path());
        assert_eq!(ids(&read.providers[0]), ["large", "small"]);
        assert!(fake.drain_requests().is_empty());
    }

    /// Anthropic's API takes the key in its own header and lists its models
    /// under `/v1`.
    #[tokio::test]
    async fn an_anthropic_provider_is_asked_in_its_own_way() {
        let root = temp_root();
        let fake = provider("/v1/models", "x-api-key", KEY.to_owned());
        let id = kept(
            root.path(),
            Protocol::Anthropic,
            &fake.url(),
            Destinations::Any,
        );
        keep_key(root.path(), &id, KEY).await;
        let listed = refresh_models(at(root.path()), &id, &any()).await.unwrap();
        assert_eq!(listed.problem, None);
        assert_eq!(ids(&listed.provider), ["large", "small"]);
        let asked = fake.next_request();
        assert_eq!(asked.header("x-api-key"), Some(KEY));
        assert!(asked.header("anthropic-version").is_some());
    }

    /// A header the person gives a provider (an account or workspace id the
    /// provider asks for beside its key) goes with the host's requests to it.
    #[tokio::test]
    async fn a_providers_own_header_goes_with_the_hosts_requests() {
        let root = temp_root();
        let fake = provider("/v1/models", "x-api-key", KEY.to_owned());
        let id = add_provider(
            root.path(),
            &model_providers::AddProvider {
                name: "Fake provider".into(),
                protocol: Protocol::Anthropic,
                endpoint: fake.url(),
                headers: vec![model_providers::RequestHeader {
                    name: " account-id ".into(),
                    value: "acct_1".into(),
                }],
            },
            Destinations::Any,
        )
        .expect("the provider is added")
        .id;
        assert_eq!(
            providers(root.path()).providers[0].headers[0].name,
            "account-id"
        );
        keep_key(root.path(), &id, KEY).await;
        let listed = refresh_models(at(root.path()), &id, &any()).await.unwrap();
        assert_eq!(listed.problem, None);
        let asked = fake.next_request();
        assert_eq!(asked.header("account-id"), Some("acct_1"));
        assert_eq!(asked.header("x-api-key"), Some(KEY));
    }

    /// A header that would stand for the key, or that is not a header at
    /// all, is refused when the provider is added.
    #[test]
    fn a_header_that_stands_for_the_key_is_refused() {
        let root = temp_root();
        for name in ["x-api-key", "Authorization", "two words"] {
            let refused = add_provider(
                root.path(),
                &model_providers::AddProvider {
                    name: "Fake provider".into(),
                    protocol: Protocol::Anthropic,
                    endpoint: "https://api.example.com".into(),
                    headers: vec![model_providers::RequestHeader {
                        name: name.into(),
                        value: "x".into(),
                    }],
                },
                Destinations::Any,
            );
            assert!(refused.is_err(), "{name}");
        }
        assert!(providers(root.path()).providers.is_empty());
    }

    /// A list that cannot be read says why, in a word the page puts its own
    /// sentence to, and the models kept before stay.
    #[tokio::test]
    async fn a_list_that_cannot_be_read_says_why_and_keeps_what_was_kept() {
        let root = temp_root();
        let fake = provider("/v1/models", "authorization", format!("Bearer {KEY}"));
        let id = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &format!("{}/v1", fake.url()),
            Destinations::Any,
        );
        // No key is kept: the provider is not asked at all.
        let unasked = refresh_models(at(root.path()), &id, &any()).await.unwrap();
        assert_eq!(unasked.problem, Some(ListingProblem::NoKey));
        assert!(fake.drain_requests().is_empty());

        keep_key(root.path(), &id, KEY).await;
        let listed = refresh_models(at(root.path()), &id, &any()).await.unwrap();
        assert_eq!(listed.problem, None);

        // The provider turns a wrong key away.
        keep_key(root.path(), &id, "sk-not-the-key").await;
        let refused = refresh_models(at(root.path()), &id, &any()).await.unwrap();
        assert_eq!(refused.problem, Some(ListingProblem::KeyRefused));
        assert_eq!(ids(&refused.provider), ["large", "small"]);
        assert_eq!(
            ids(&providers(root.path()).providers[0]),
            ["large", "small"]
        );

        // A provider with no list at its address.
        let listless = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &format!("{}/elsewhere", fake.url()),
            Destinations::Any,
        );
        keep_key(root.path(), &listless, KEY).await;
        let none = refresh_models(at(root.path()), &listless, &any())
            .await
            .unwrap();
        assert_eq!(none.problem, Some(ListingProblem::NoList));

        // One that answers something else.
        let other = Responder::handle(|_| Some(Reply::status(200).body("<html>Welcome</html>")));
        let odd = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &other.url(),
            Destinations::Any,
        );
        keep_key(root.path(), &odd, KEY).await;
        let unreadable = refresh_models(at(root.path()), &odd, &any()).await.unwrap();
        assert_eq!(unreadable.problem, Some(ListingProblem::Unreadable));

        // One that is not there.
        let gone = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        let absent = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &gone,
            Destinations::Any,
        );
        keep_key(root.path(), &absent, KEY).await;
        let unreachable = refresh_models(at(root.path()), &absent, &any())
            .await
            .unwrap();
        assert_eq!(unreachable.problem, Some(ListingProblem::Unreachable));

        // And one nobody added is a refusal, not a list.
        assert!(
            refresh_models(at(root.path()), "nobody's", &any())
                .await
                .is_err()
        );
    }

    /// A provider is asked about a key where its answer says of the key: by
    /// its list of models, and `OpenRouter`, which lists its models to
    /// anyone, at the address where it says of a key. One that lists no
    /// models has nothing that says of a key.
    #[test]
    fn a_key_is_asked_about_where_its_provider_says_of_one() {
        assert_eq!(
            key_question(&Preset::OPENROUTER.profile()).as_deref(),
            Some("https://openrouter.ai/api/v1/key")
        );
        for preset in [Preset::OPENAI, Preset::ANTHROPIC, Preset::GEMINI] {
            let profile = preset.profile();
            assert_eq!(key_question(&profile), transform::models_url(&profile));
            assert!(key_question(&profile).is_some(), "{}", preset.slug());
        }
        let mut listless = Preset::OPENAI.profile();
        listless.models_path = Some(String::new());
        assert_eq!(key_question(&listless), None);
    }

    /// What a provider answers to the request that carries a key says of
    /// the key: yes, no, nothing at all, or not now. A key no request can
    /// carry is one it never issued, and a provider this server does not
    /// call is asked nothing.
    #[tokio::test]
    async fn a_providers_answer_says_of_the_key_it_was_shown() {
        let root = temp_root();
        let fake = Responder::handle(|request| {
            let status = match request.header("authorization") {
                Some("Bearer sk-fake-taken") => 200,
                Some("Bearer sk-fake-malformed") => 400,
                Some("Bearer sk-fake-unknown") => 401,
                Some("Bearer sk-fake-forbidden") => 403,
                Some("Bearer sk-fake-listless") => 404,
                Some("Bearer sk-fake-busy") => 429,
                Some("Bearer sk-fake-broken") => 500,
                _ => return None,
            };
            Some(Reply::status(status))
        });
        let id = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &format!("{}/v1", fake.url()),
            Destinations::Any,
        );
        let profile = provider_config(root.path())
            .profiles
            .into_iter()
            .find(|profile| profile.id == id)
            .expect("the provider is kept");
        for (key, said) in [
            ("sk-fake-taken", Said::Takes),
            ("sk-fake-malformed", Said::Refuses),
            ("sk-fake-unknown", Said::Refuses),
            ("sk-fake-forbidden", Said::Refuses),
            ("sk-fake\u{1}carried-by-no-request", Said::Refuses),
            ("sk-fake-listless", Said::Nothing),
            ("sk-fake-busy", Said::NotNow),
            ("sk-fake-broken", Said::NotNow),
            ("sk-fake-given-no-answer", Said::NotNow),
        ] {
            assert_eq!(
                asked_about(&profile, key, &any()).await,
                said,
                "{}",
                key.escape_debug()
            );
        }
        fake.drain_requests();
        assert_eq!(
            asked_about(&profile, "sk-fake-taken", &public()).await,
            Said::Nothing
        );
        assert!(fake.drain_requests().is_empty());
    }

    /// A fresh list replaces the old one, except a model a choice names:
    /// that one stays though the provider no longer lists it.
    #[tokio::test]
    async fn a_chosen_model_stays_when_the_list_no_longer_has_it() {
        let root = temp_root();
        let fake = provider("/v1/models", "authorization", format!("Bearer {KEY}"));
        let id = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &format!("{}/v1", fake.url()),
            Destinations::Any,
        );
        keep_key(root.path(), &id, KEY).await;
        for model in ["retired", "stray"] {
            add_model(root.path(), &id, model).expect("a model is named by hand");
        }
        set_assignments(
            root.path(),
            &["subtask".into()],
            (Some(id.clone()), Some("retired".into())),
        )
        .expect("the model is chosen");

        let listed = refresh_models(at(root.path()), &id, &any()).await.unwrap();
        assert_eq!(listed.problem, None);
        assert_eq!(ids(&listed.provider), ["large", "retired", "small"]);
    }

    /// Without its operator's leave a host keeps and calls only https
    /// addresses on the internet: not its own network by address, not by a
    /// name that resolves into it, and not a provider kept while it still
    /// reached there.
    #[tokio::test]
    async fn a_host_calls_only_https_addresses_on_the_internet_unless_let() {
        let root = temp_root();
        for endpoint in [
            "http://models.example/v1",
            "https://127.0.0.1:8443/v1",
            "https://10.0.0.7/v1",
            "https://[::1]/v1",
            "https://localhost/v1",
            "https://models.lan/v1",
            "https://someone:secret@models.example/v1",
            "ftp://models.example/v1",
            "models.example/v1",
        ] {
            let refused = add_provider(
                root.path(),
                &model_providers::AddProvider {
                    name: "Inside".into(),
                    protocol: Protocol::OpenAiCompatible,
                    endpoint: endpoint.into(),
                    headers: Vec::new(),
                },
                Destinations::Public,
            );
            assert!(refused.is_err(), "{endpoint} is kept");
        }
        assert!(providers(root.path()).providers.is_empty());
        // The operator's leave reaches the host's own network, there alone
        // without TLS.
        assert!(kept_location("http://127.0.0.1:8000/v1", Destinations::Any).is_ok());
        assert!(kept_location("http://models.example/v1", Destinations::Any).is_err());

        let fake = provider("/v1/models", "authorization", format!("Bearer {KEY}"));
        let inside = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &format!("{}/v1", fake.url()),
            Destinations::Any,
        );
        keep_key(root.path(), &inside, KEY).await;
        let uncalled = refresh_models(at(root.path()), &inside, &public())
            .await
            .unwrap();
        assert_eq!(uncalled.problem, Some(ListingProblem::NotAllowed));

        let named = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &format!("https://models.example:{}/v1", fake.port()),
            Destinations::Public,
        );
        keep_key(root.path(), &named, KEY).await;
        let resolves_inside: Lookup =
            Arc::new(|_| Box::pin(async { Ok(vec![IpAddr::from([127, 0, 0, 1])]) }));
        let undialled = refresh_models(
            at(root.path()),
            &named,
            &Reach {
                destinations: Destinations::Public,
                lookup: resolves_inside,
            },
        )
        .await
        .unwrap();
        assert_eq!(undialled.problem, Some(ListingProblem::Unreachable));
        assert!(fake.drain_requests().is_empty());
    }

    /// A model named by hand is kept once, under the id the provider knows
    /// it by.
    #[test]
    fn a_model_is_named_by_hand_where_a_provider_lists_none() {
        let root = temp_root();
        let id = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            "https://models.example/v1",
            Destinations::Public,
        );
        let naming = |model: &str| add_model(root.path(), &id, model);
        naming(" typed-model ").expect("a model is named");
        let again = naming("typed-model").expect("naming it again changes nothing");
        assert_eq!(ids(&again), ["typed-model"]);
        for unusable in ["", "   ", "two\nlines"] {
            assert!(naming(unusable).is_err(), "{unusable:?}");
        }
        assert!(add_model(root.path(), "nobody's", "typed-model").is_err());
    }

    /// A provider at `endpoint` that offers `models`, each named by hand.
    fn offering(root: &Path, endpoint: &str, models: &[&str]) -> String {
        let id = kept(
            root,
            Protocol::OpenAiCompatible,
            endpoint,
            Destinations::Public,
        );
        for model in models {
            add_model(root, &id, model).expect("a model is named");
        }
        id
    }

    fn choose(
        root: &Path,
        kinds: &[&str],
        provider: &str,
        model: &str,
    ) -> Result<ModelProviders, String> {
        set_assignments(
            root,
            &kinds
                .iter()
                .map(|kind| (*kind).to_owned())
                .collect::<Vec<_>>(),
            (Some(provider.into()), Some(model.into())),
        )
    }

    /// The provider and model `kind` runs on in `read`.
    fn runs_on(read: &ModelProviders, kind: &str) -> Option<(String, String)> {
        read.assignments
            .iter()
            .find(|chosen| chosen.kind == kind)
            .map(|chosen| (chosen.provider.clone(), chosen.model.clone()))
    }

    /// Two providers with a default of the first, the main thread on the
    /// first and sub-agents and quick judgments on the second: their ids.
    fn chosen(root: &Path) -> (String, String) {
        let first = offering(root, "https://first.example/v1", &["everyday", "main"]);
        let second = offering(root, "https://second.example/v1", &["quick", "sub"]);
        set_default(root, &first, "everyday").expect("a default is chosen");
        choose(root, &["request", "task"], &first, "main").expect("the main thread's model");
        choose(root, &["subtask"], &second, "sub").expect("the sub-agents' model");
        set_assignment(
            root,
            "classifier",
            (Some(second.clone()), Some("quick".into())),
        )
        .expect("the model for quick judgments");
        (first, second)
    }

    /// A default and a model for each kind of work are kept as the model
    /// configuration every reader of the store reads, and read back.
    #[test]
    fn a_default_and_a_model_for_each_kind_of_work_are_kept_and_read_back() {
        let root = temp_root();
        let (first, second) = chosen(root.path());

        let read = providers(root.path());
        assert_eq!(read.default_provider.as_deref(), Some(first.as_str()));
        let default_model = read
            .providers
            .iter()
            .find(|provider| provider.id == first)
            .and_then(|provider| provider.default_model.as_deref());
        assert_eq!(default_model, Some("everyday"));
        for kind in ["request", "task"] {
            assert_eq!(runs_on(&read, kind), Some((first.clone(), "main".into())));
        }
        assert_eq!(
            runs_on(&read, "subtask"),
            Some((second.clone(), "sub".into()))
        );
        assert_eq!(
            runs_on(&read, "classifier"),
            Some((second.clone(), "quick".into()))
        );

        // What a reader of the store resolves is the same.
        let config = provider_config(root.path());
        let resolved = |kind| {
            config
                .interaction_selection(kind)
                .map(|(profile, model)| (profile.id.clone(), model.id.clone()))
        };
        assert_eq!(
            resolved(Interaction::Task),
            Some((first.clone(), "main".into()))
        );
        assert_eq!(resolved(Interaction::Subtask), Some((second, "sub".into())));
        assert_eq!(resolved(Interaction::OneShot), None);
        let active = config.active_profile().expect("the default provider");
        assert_eq!(
            (active.id.as_str(), active.default_model.as_deref()),
            (first.as_str(), Some("everyday"))
        );
    }

    /// A choice names a model its provider offers and kinds of work that
    /// exist, and half a choice changes nothing. One cleared follows the
    /// default again, and a provider removed takes the choices that named
    /// it.
    #[tokio::test]
    async fn half_a_choice_changes_nothing_and_a_cleared_one_follows_the_default() {
        let root = temp_root();
        let (first, second) = chosen(root.path());
        let read = providers(root.path());

        assert!(set_default(root.path(), &first, "sub").is_err());
        assert!(choose(root.path(), &["request", "errand"], &second, "sub").is_err());
        assert!(choose(root.path(), &[], &second, "sub").is_err());
        assert!(choose(root.path(), &["task"], &second, "main").is_err());
        assert_eq!(providers(root.path()), read);

        let following = set_assignments(
            root.path(),
            &["request".into(), "task".into()],
            (None, None),
        )
        .expect("the main thread follows the default");
        assert_eq!(runs_on(&following, "request"), None);
        assert_eq!(runs_on(&following, "task"), None);
        assert!(runs_on(&following, "subtask").is_some());

        let remaining = remove_provider(at(root.path()), &second)
            .await
            .expect("the provider is removed");
        assert!(remaining.assignments.is_empty(), "{remaining:?}");
        assert_eq!(remaining.default_provider.as_deref(), Some(first.as_str()));
    }

    /// The download request the models provider sends this computer's manager carries the
    /// workspace's local model provider key, and a workspace that keeps none sends none.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_hub_download_carries_the_workspaces_local_provider_key() {
        use std::io::{Read as _, Write as _};
        use std::sync::Arc;
        use std::sync::Mutex;

        let root = temp_root();
        let id = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            "http://127.0.0.1:8000/v1",
            Destinations::Any,
        );
        keep_key(root.path(), &id, KEY).await;
        let anonymous = temp_root();
        kept(
            anonymous.path(),
            Protocol::OpenAiCompatible,
            "http://127.0.0.1:8000/v1",
            Destinations::Any,
        );

        let listener = std::os::unix::net::UnixListener::bind(root.path().join("models.sock"))
            .expect("a model service socket");
        let socket = root.path().join("models.sock");
        let asked: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
        let seen = Arc::clone(&asked);
        let serving = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("a request");
                let mut size = [0_u8; 4];
                stream.read_exact(&mut size).expect("a request's length");
                let mut body = vec![0_u8; usize::try_from(u32::from_be_bytes(size)).unwrap()];
                stream.read_exact(&mut body).expect("a request's body");
                seen.lock()
                    .unwrap()
                    .push(serde_json::from_slice(&body).expect("a typed request"));
                let answer = br#"{"ok":true,"output":null}"#;
                stream
                    .write_all(&u32::try_from(answer.len()).unwrap().to_be_bytes())
                    .and_then(|()| stream.write_all(answer))
                    .expect("an answer");
            }
        });

        let download = |accept_license| ModelsAction::InstallHubModel {
            repo: "acme/Chat-GGUF".into(),
            revision: "abc".into(),
            variant: "Q4_K_M".into(),
            accept_license: Some(accept_license),
        };
        let (keys, path) = at(root.path());
        super::local_hub::ask_at((keys, path), &socket, download(true))
            .await
            .expect("the manager takes the download");
        let (keys, path) = at(anonymous.path());
        super::local_hub::ask_at((keys, path), &socket, download(true))
            .await
            .expect("the manager takes the download");
        serving.join().expect("the model service answered both");

        let asked = asked.lock().unwrap();
        assert_eq!(asked[0]["action"]["verb"], "hub_install");
        assert_eq!(asked[0]["action"]["token"], KEY);
        assert!(
            asked[1]["action"].get("token").is_none(),
            "a workspace that keeps no key sends none: {}",
            asked[1]
        );
        drop(asked);
    }

    /// Saving a new API key dynamically loads the provider's models in the same
    /// request and selects a default model without requiring a separate manual refresh.
    #[tokio::test]
    async fn take_key_dynamically_loads_models_and_sets_default() {
        let root = temp_root();
        let fake = provider("/v1/models", "authorization", format!("Bearer {KEY}"));
        let id = kept(
            root.path(),
            Protocol::OpenAiCompatible,
            &format!("{}/v1", fake.url()),
            Destinations::Any,
        );

        let view = take_key(
            at(root.path()),
            SetKey {
                provider: id.clone(),
                key: KEY.into(),
            },
            None,
            &any(),
        )
        .await
        .expect("saving a valid key loads its models");
        assert_eq!(ids(&view), ["large", "small"]);
        assert!(view.default_model.is_some());
        // Validated and listed in a single HTTP request.
        assert_eq!(fake.drain_requests().len(), 1);
        let read = providers(root.path());
        assert_eq!(read.default_provider.as_deref(), Some(id.as_str()));
        assert_eq!(ids(&read.providers[0]), ["large", "small"]);

        // Existing hand-added models and default survive dynamic loading on key save.
        let root2 = temp_root();
        let id2 = kept(
            root2.path(),
            Protocol::OpenAiCompatible,
            &format!("{}/v1", fake.url()),
            Destinations::Any,
        );
        add_model(root2.path(), &id2, "custom-model").unwrap();
        set_default(root2.path(), &id2, "custom-model").unwrap();
        let view2 = take_key(
            at(root2.path()),
            SetKey {
                provider: id2,
                key: KEY.into(),
            },
            None,
            &any(),
        )
        .await
        .expect("saving a key preserves hand-added models while merging listed ones");
        assert_eq!(ids(&view2), ["custom-model", "large", "small"]);
        assert_eq!(view2.default_model.as_deref(), Some("custom-model"));
    }
}

#[cfg(all(test, feature = "agents"))]
#[path = "openai_sign_in_tests.rs"]
pub(crate) mod openai_sign_in_tests;

#[cfg(all(test, feature = "agents"))]
#[path = "sign_in_flows_tests.rs"]
pub(crate) mod sign_in_flows_tests;
