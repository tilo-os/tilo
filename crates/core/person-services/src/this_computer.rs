//! The model a computer's Agent models pane chose, linked as the workspace's.
//!
//! A workspace's agents answer on the one model configuration it keeps ([`crate::model_answers`]).
//! On a person's computer that configuration is also where the computer's own Agent models pane
//! puts its choice: a model this computer runs itself (Ollama, llama.cpp, a server on its
//! network) joins the workspace's providers, and the workspace's work runs on it. Nothing reads
//! the computer's pane in its place: a choice that is not linked here answers nothing.
//!
//! A choice is linked in one of three ways ([`Linking`]). A computer that held a choice before
//! links it once into each workspace it keeps, filling only what the workspace has not chosen
//! itself. Afterwards a new choice in the pane follows into the workspaces that still run on
//! this computer's last one. And a person who wants their computer's choice in a workspace that
//! chose another says so ([`tilo_workspace_records::models::LINK_THIS_COMPUTER`]).
//!
//! Only a provider that is asked without a key is linked: a computer keeps no provider keys, and a
//! sign-in made on it stays on it. A choice of anything else is left where it is.

use std::path::Path;

use agent_provider_config::{
    AgentModel, EndpointLocation, Interaction, ModelDescriptor, ProviderConfig, ProviderProfile,
};
use serde::{Deserialize, Serialize};
use settings_store::SettingsSource as _;
use tilo_workspace_records::models::{
    ChosenModel, ComputerChoice, ComputerProvider, Protocol as SurfaceProtocol,
};

use crate::person_settings::{provider_config, save_provider_config};

/// The section of a workspace's settings that keeps what this computer linked into it last.
const LINKED_SECTION: &str = "agent_providers_this_computer";
/// Its one leaf.
const LINKED_KEY: &str = "linked";

/// How a computer's choice is linked into a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linking {
    /// The first time this computer links into the workspace: only what the workspace has not
    /// chosen is filled, and a workspace this computer linked into before is left as it is.
    Once,
    /// The pane's choice changed: it is linked where the workspace still runs on what this
    /// computer linked last, or on nothing.
    Following,
    /// The person asked for it: the choice is the workspace's, whatever it ran on before.
    Chosen,
}

/// What this computer linked into a workspace last: the default and the model of each kind.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct LinkedLast {
    default: Option<AgentModel>,
    kinds: std::collections::BTreeMap<String, AgentModel>,
}

/// The choice `computer` holds that a workspace can run on: the default provider and its model,
/// the model of each kind of work, and the providers they name. A provider that needs a key or a
/// sign-in, or is switched off, is no part of it.
struct Choice {
    default: Option<AgentModel>,
    kinds: Vec<(Interaction, AgentModel)>,
    profiles: Vec<ProviderProfile>,
}

impl Choice {
    fn of(computer: &ProviderConfig) -> Self {
        let linkable = |id: &str, model: &str| {
            computer
                .profiles
                .iter()
                .find(|profile| profile.id == id)
                .filter(|profile| {
                    profile.enabled
                        && profile.sign_in.is_none()
                        && profile.credential.is_none()
                        && profile.location != EndpointLocation::Hosted
                        && profile.models.iter().any(|known| known.id == model)
                })
        };
        let mut profiles: Vec<ProviderProfile> = Vec::new();
        let mut take = |profile: &ProviderProfile| {
            if !profiles.iter().any(|known| known.id == profile.id) {
                profiles.push(profile.clone());
            }
        };
        let default = computer.active_profile().and_then(|profile| {
            let model = profile.default_model.clone()?;
            let profile = linkable(&profile.id, &model)?;
            take(profile);
            Some(AgentModel {
                profile: profile.id.clone(),
                model,
            })
        });
        let kinds = Interaction::ALL
            .iter()
            .filter_map(|kind| {
                let chosen = computer.interaction_models.get(kind.id())?;
                take(linkable(&chosen.profile, &chosen.model)?);
                Some((*kind, chosen.clone()))
            })
            .collect();
        Self {
            default,
            kinds,
            profiles,
        }
    }
}

impl Choice {
    /// What this computer's pane chose, as the workspace's typed action carries it to a host
    /// that keeps the workspace elsewhere ([`tilo_workspace_records::models::LINK_THIS_COMPUTER`]):
    /// the providers it runs itself, and the model each slot runs on.
    fn as_sent(&self) -> ComputerChoice {
        ComputerChoice {
            providers: self
                .profiles
                .iter()
                .map(|profile| ComputerProvider {
                    id: profile.id.clone(),
                    name: profile.label.clone(),
                    protocol: match profile.protocol {
                        agent_provider_config::ProviderProtocol::OpenAiCompatible => {
                            SurfaceProtocol::OpenAiCompatible
                        }
                        agent_provider_config::ProviderProtocol::Anthropic => {
                            SurfaceProtocol::Anthropic
                        }
                    },
                    endpoint: profile.endpoint.clone(),
                    models: profile
                        .models
                        .iter()
                        .map(|model| model.id.clone())
                        .collect(),
                    default_model: profile.default_model.clone(),
                })
                .collect(),
            default: self.default.as_ref().map(|chosen| ChosenModel {
                kind: None,
                provider: chosen.profile.clone(),
                model: chosen.model.clone(),
            }),
            kinds: self
                .kinds
                .iter()
                .map(|(kind, chosen)| ChosenModel {
                    kind: Some(kind.id().to_owned()),
                    provider: chosen.profile.clone(),
                    model: chosen.model.clone(),
                })
                .collect(),
        }
    }
}

/// What `computer`'s Agent models pane chose, as the workspace's link action carries it: the
/// providers it runs itself and the model each kind of work runs on, with no key and nothing
/// hosted.
#[must_use]
pub fn computer_choice(computer: &ProviderConfig) -> ComputerChoice {
    Choice::of(computer).as_sent()
}

/// The id a provider the computer serves is kept under in `config`: the pane's own where the
/// workspace has none there, else a free one made from the name.
fn device_provider_id(config: &ProviderConfig, wanted: &str, name: &str) -> String {
    if !wanted.is_empty()
        && !config
            .profiles
            .iter()
            .any(|profile| profile.id == wanted && profile.device.is_none())
    {
        return wanted.to_owned();
    }
    let base: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let base = base.trim_matches('-').to_owned();
    let base = if base.is_empty() {
        "device-model".to_owned()
    } else {
        base
    };
    let mut id = base.clone();
    let mut suffix: u32 = 2;
    while config.profiles.iter().any(|profile| profile.id == id) {
        id = format!("{base}-{suffix}");
        suffix = suffix.saturating_add(1);
    }
    id
}

/// Keep the model `computer`'s pane chose as `device`'s, named by its key `key` and the name
/// `label`: the providers it runs itself join the workspace's as providers that device serves,
/// and the slots the pane chose run on them. A provider this device served before and the pane
/// no longer offers is taken out. Whether the workspace's models changed.
///
/// # Errors
/// The choice names nothing this computer may serve, or one of its addresses is not on the
/// device's own network.
#[expect(
    clippy::too_many_lines,
    reason = "one device's whole choice kept at once, so the workspace never holds half of it"
)]
pub fn serve_choice(
    root: &Path,
    (key, label): (&str, &str),
    computer: &ComputerChoice,
) -> Result<bool, String> {
    if computer.providers.is_empty() {
        return Err("This computer runs no model to serve".to_owned());
    }
    let mut config = provider_config(root);
    let was = config.clone();
    let mut serves = std::collections::BTreeMap::<String, String>::new();
    for provider in &computer.providers {
        // Only a model this computer itself runs is served to a workspace kept elsewhere: its
        // address is a loopback one, the host never calls it, and a device that is not the
        // person's laptop can never be made to call another address by a member's ask.
        if EndpointLocation::of_endpoint(&provider.endpoint) != Some(EndpointLocation::ThisDevice) {
            return Err(format!("{} is not a model on this computer", provider.name));
        }
        if provider.models.is_empty() {
            return Err(format!("{} offers no model", provider.name));
        }
        let id = device_provider_id(&config, &provider.id, &provider.name);
        let models: Vec<ModelDescriptor> = provider
            .models
            .iter()
            .map(|model| ModelDescriptor::new(model.as_str()))
            .collect();
        let protocol = match provider.protocol {
            SurfaceProtocol::OpenAiCompatible => {
                agent_provider_config::ProviderProtocol::OpenAiCompatible
            }
            SurfaceProtocol::Anthropic => agent_provider_config::ProviderProtocol::Anthropic,
        };
        if let Some(profile) = config.profiles.iter_mut().find(|profile| profile.id == id) {
            profile.label.clone_from(&provider.name);
            profile.protocol = protocol;
            profile.endpoint.clone_from(&provider.endpoint);
            profile.location = EndpointLocation::Device;
            profile.device = Some(key.to_owned());
            profile.device_label = Some(label.to_owned());
            profile.credential = None;
            profile.sign_in = None;
            profile.enabled = true;
            profile.models = models;
            profile.default_model = provider
                .default_model
                .clone()
                .filter(|model| profile.models.iter().any(|offered| &offered.id == model));
        } else {
            let mut profile = ProviderProfile {
                id: id.clone(),
                label: provider.name.clone(),
                protocol,
                endpoint: provider.endpoint.clone(),
                location: EndpointLocation::Device,
                device: Some(key.to_owned()),
                device_label: Some(label.to_owned()),
                enabled: true,
                default_model: provider.default_model.clone(),
                ..ProviderProfile::default()
            };
            profile.models = models;
            config.profiles.push(profile);
        }
        serves.insert(provider.id.clone(), id);
    }
    // A provider this device served before, and this choice does not, is taken out of the
    // workspace with the slots that ran on it.
    let removed: Vec<String> = config
        .profiles
        .iter()
        .filter(|profile| profile.device.as_deref() == Some(key))
        .filter(|profile| !serves.values().any(|id| *id == profile.id))
        .map(|profile| profile.id.clone())
        .collect();
    if !removed.is_empty() {
        config
            .profiles
            .retain(|profile| !removed.contains(&profile.id));
        if config
            .default_profile
            .as_ref()
            .is_some_and(|default| removed.contains(default))
        {
            config.default_profile = None;
        }
        config
            .interaction_models
            .retain(|_, chosen| !removed.contains(&chosen.profile));
    }
    if let Some(chosen) = &computer.default
        && let Some(id) = serves.get(&chosen.provider)
    {
        config.default_profile = Some(id.clone());
        if let Some(profile) = config.profiles.iter_mut().find(|profile| &profile.id == id) {
            profile.default_model = Some(chosen.model.clone());
        }
    }
    for chosen in &computer.kinds {
        let (Some(kind), Some(id)) = (
            chosen
                .kind
                .as_deref()
                .and_then(|kind| Interaction::ALL.iter().find(|each| each.id() == kind)),
            serves.get(&chosen.provider),
        ) else {
            continue;
        };
        config
            .set_interaction_model(
                *kind,
                Some(AgentModel {
                    profile: id.clone(),
                    model: chosen.model.clone(),
                }),
            )
            .map_err(str::to_owned)?;
    }
    let changed = config != was;
    if changed {
        save_provider_config(root, &config)?;
    }
    Ok(changed)
}

/// The workspace's default, as a choice names it.
fn default_of(config: &ProviderConfig) -> Option<AgentModel> {
    let profile = config.active_profile()?;
    Some(AgentModel {
        profile: profile.id.clone(),
        model: profile.default_model.clone()?,
    })
}

fn linked_last(root: &Path) -> Option<LinkedLast> {
    let store = settings_store::profile(root);
    let document = store.load();
    let value = document.get(LINKED_SECTION)?.get(LINKED_KEY)?.clone();
    match serde_json::from_value(value) {
        Ok(linked) => Some(linked),
        // Read as nothing linked yet: the computer's choice is linked again, once.
        Err(error) => {
            tracing::warn!(%error, "what this computer linked into a workspace is unreadable");
            None
        }
    }
}

fn keep_linked(root: &Path, linked: &LinkedLast) -> Result<(), String> {
    let store = settings_store::profile(root);
    let value = serde_json::to_value(linked).map_err(|error| error.to_string())?;
    store
        .update_section(
            LINKED_SECTION,
            serde_json::Map::from_iter([(LINKED_KEY.to_owned(), value)]),
        )
        .map_err(|error| error.to_string())
}

/// Link `computer`'s choice into the model configuration kept at `root`, as `how` says. Whether
/// the configuration changed.
fn link(root: &Path, computer: &ProviderConfig, how: Linking) -> Result<bool, String> {
    let before = linked_last(root);
    if how == Linking::Once && before.is_some() {
        return Ok(false);
    }
    let choice = Choice::of(computer);
    let mut config = provider_config(root);
    let was = config.clone();
    // What decides each slot: whether the workspace has chosen it itself.
    let takes = |current: Option<&AgentModel>, last: Option<&AgentModel>| match how {
        Linking::Chosen => true,
        Linking::Once => current.is_none(),
        Linking::Following => current.is_none() || current == last,
    };
    for profile in &choice.profiles {
        // A provider the workspace keeps already under this id keeps its own name and key.
        if let Some(known) = config
            .profiles
            .iter_mut()
            .find(|known| known.id == profile.id)
        {
            known.endpoint.clone_from(&profile.endpoint);
            known.protocol = profile.protocol;
            known.location = profile.location;
            known.models.clone_from(&profile.models);
            known.enabled = true;
        } else {
            let mut profile = profile.clone();
            profile.credential = None;
            config.profiles.push(profile);
        }
    }
    // A slot this computer does not take now keeps what it linked there last, so the workspace
    // follows it there only while it still runs on that.
    let mut linked = before.clone().unwrap_or_default();
    if let Some(default) = &choice.default
        && takes(
            default_of(&config).as_ref(),
            before.as_ref().and_then(|last| last.default.as_ref()),
        )
    {
        config.default_profile = Some(default.profile.clone());
        if let Some(profile) = config
            .profiles
            .iter_mut()
            .find(|profile| profile.id == default.profile)
        {
            profile.default_model = Some(default.model.clone());
        }
        linked.default = Some(default.clone());
    }
    for (kind, chosen) in &choice.kinds {
        let last = before.as_ref().and_then(|last| last.kinds.get(kind.id()));
        if takes(config.interaction_models.get(kind.id()), last) {
            config
                .set_interaction_model(*kind, Some(chosen.clone()))
                .map_err(str::to_owned)?;
            linked.kinds.insert(kind.id().to_owned(), chosen.clone());
        }
    }
    // A provider linked for no slot is not left behind in the workspace.
    config.profiles.retain(|profile| {
        was.profiles.iter().any(|known| known.id == profile.id)
            || linked
                .default
                .as_ref()
                .is_some_and(|d| d.profile == profile.id)
            || linked.kinds.values().any(|k| k.profile == profile.id)
    });
    let changed = config != was;
    if changed {
        save_provider_config(root, &config)?;
    }
    // Once is once: kept even where the workspace took nothing, so it is not asked again.
    if before.as_ref() != Some(&linked) {
        keep_linked(root, &linked)?;
    }
    Ok(changed)
}

impl crate::PersonServices {
    /// Link `computer`'s Agent models choice into `workspace`'s model configuration on this
    /// computer, as `how` says ([`Linking`]). Whether the workspace's models changed. It reads
    /// and writes the settings from disk, so an asynchronous caller asks it off the runtime's
    /// workers.
    ///
    /// # Errors
    /// The workspace's settings could not be written.
    pub fn link_this_computer(
        &self,
        workspace: &str,
        computer: &ProviderConfig,
        how: Linking,
    ) -> Result<bool, String> {
        let root = self.workspace_root(workspace);
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let changed = link(&root, computer, how)?;
        if changed {
            self.person_settings_changed();
        }
        Ok(changed)
    }

    /// Link this computer's Agent models choice into every workspace this service keeps, once,
    /// and from then on each new choice the pane makes into the workspaces that still run on
    /// this computer's last ([`Linking`]). A workspace the service starts keeping later is linked
    /// once as it is held. The choice is read from this process's settings, the computer's own;
    /// it is followed for as long as the service runs.
    pub fn follow_this_computer(&self) {
        if let Some(source) = settings_store::source() {
            self.follow_choice_in(source);
        }
    }

    /// [`Self::follow_this_computer`], with the choice read from `source`.
    pub fn follow_choice_in(&self, source: std::sync::Arc<dyn settings_store::SettingsSource>) {
        let (ringer, mut rings) = tokio::sync::mpsc::unbounded_channel::<()>();
        let listener: std::sync::Arc<settings_store::Listener> = std::sync::Arc::new(move || {
            let _ = ringer.send(());
        });
        source.changes().listen(&listener);
        let mut holds = self.reading_holds();
        let workspaces = self.clone();
        tokio::spawn(async move {
            // The settings ring it for as long as it is held.
            let _listening = listener;
            let mut linked = std::collections::BTreeSet::<String>::new();
            let mut seen: Option<ProviderConfig> = None;
            loop {
                holds.mark_unchanged();
                let held = workspaces.reading_workspaces();
                let linking = workspaces.clone();
                let before = seen.clone();
                let known = linked.clone();
                let from = std::sync::Arc::clone(&source);
                let read = tokio::task::spawn_blocking(move || {
                    let computer = ProviderConfig::load_in(&*from);
                    // Every change of the settings rings; only a change of the choice follows.
                    let follows = before.as_ref().is_some_and(|before| *before != computer);
                    for workspace in &held {
                        let how = if !known.contains(workspace) {
                            Linking::Once
                        } else if follows {
                            Linking::Following
                        } else {
                            continue;
                        };
                        if let Err(error) = linking.link_this_computer(workspace, &computer, how) {
                            tracing::warn!(%workspace, %error, "this computer's model choice is not linked into a workspace");
                        }
                    }
                    (computer, held)
                })
                .await;
                match read {
                    Ok((computer, held)) => {
                        seen = Some(computer);
                        linked.extend(held);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "this computer's model choice was not read");
                    }
                }
                tokio::select! {
                    heard = rings.recv() => {
                        if heard.is_none() {
                            return;
                        }
                        while rings.try_recv().is_ok() {}
                    }
                    held = holds.changed() => {
                        if held.is_err() {
                            return;
                        }
                    }
                }
            }
        });
    }

    /// `workspace`'s model configuration on this host: its providers, with what each offers,
    /// and the model each kind of its work runs on. No key: a provider names its vault entry.
    #[must_use]
    pub fn workspace_models(&self, workspace: &str) -> ProviderConfig {
        provider_config(&self.workspace_root(workspace))
    }
}

/// The model configuration of `workspace` that the workspace service keeping its state under
/// `service_root` holds: what [`Workspaces::workspace_models`] answers, for a reader beside that
/// service on the same computer.
#[must_use]
pub fn workspace_models_at(service_root: &Path, workspace: &str) -> ProviderConfig {
    provider_config(&workspace_root_at(service_root, workspace))
}

/// Link `computer`'s choice into `workspace` as [`Workspaces::link_this_computer`] does, for a
/// writer beside the workspace service keeping its state under `service_root` on the same
/// computer: one that holds the directory but not the service.
///
/// # Errors
/// The workspace's settings could not be written.
pub fn link_this_computer_at(
    service_root: &Path,
    workspace: &str,
    computer: &ProviderConfig,
    how: Linking,
) -> Result<bool, String> {
    let root = workspace_root_at(service_root, workspace);
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    link(&root, computer, how)
}

/// Where the workspace service keeping its state under `service_root` keeps `workspace`'s
/// settings: the store directory `workspace_stores::workspace_store_dir` names under the
/// service's own root, where the service itself answers it.
fn workspace_root_at(service_root: &Path, workspace: &str) -> std::path::PathBuf {
    tilo_workspace_service::workspaces::workspace_stores::workspace_store_dir(
        service_root,
        workspace,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_provider_config::{ModelDescriptor, ProviderProtocol};

    /// A model server on this computer, as its Agent models pane keeps it: Ollama on loopback,
    /// asked without a key, offering `models`, of which agents answer with `chosen`.
    fn ollama(models: &[&str], chosen: &str) -> ProviderConfig {
        let profile = ProviderProfile {
            id: "ollama".to_owned(),
            label: "Ollama".to_owned(),
            protocol: ProviderProtocol::OpenAiCompatible,
            endpoint: "http://127.0.0.1:11434/v1".to_owned(),
            location: EndpointLocation::ThisDevice,
            models: models
                .iter()
                .map(|model| ModelDescriptor {
                    tool_calling: true,
                    ..ModelDescriptor::new(*model)
                })
                .collect(),
            default_model: Some(chosen.to_owned()),
            ..ProviderProfile::local_vllm()
        };
        ProviderConfig {
            default_profile: Some(profile.id.clone()),
            profiles: vec![profile],
            ..ProviderConfig::default()
        }
    }

    /// A model chosen in the computer's Agent models pane before agents answered on the
    /// workspace's models is linked into the workspace once, with no key; each later pick in
    /// the pane follows into it while it still runs on the computer's last choice, and never
    /// over a model the workspace chose itself.
    #[test]
    fn the_computers_model_choice_is_linked_once_and_then_followed() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let default_model = |root: &Path| default_of(&provider_config(root)).map(|d| d.model);

        let chose = ollama(&["llama3.2", "qwen3", "mistral"], "llama3.2");
        assert!(
            link(root, &chose, Linking::Once).unwrap(),
            "the computer's choice becomes the workspace's"
        );
        assert!(
            !link(root, &chose, Linking::Once).unwrap(),
            "once: a workspace it was linked into is not linked again"
        );
        let models = provider_config(root);
        assert_eq!(models.default_profile.as_deref(), Some("ollama"));
        assert!(
            models
                .profiles
                .iter()
                .all(|profile| profile.credential.is_none()),
            "no key comes with it"
        );
        assert_eq!(default_model(root).as_deref(), Some("llama3.2"));

        // Another pick in the pane: the workspace, still on the computer's choice, follows.
        let picked = ollama(&["llama3.2", "qwen3", "mistral"], "qwen3");
        assert!(link(root, &picked, Linking::Following).unwrap());
        assert_eq!(default_model(root).as_deref(), Some("qwen3"));

        // The workspace chose a model of its own: the pane's next pick leaves it alone.
        let mut own = provider_config(root);
        own.profiles[0].default_model = Some("mistral".to_owned());
        save_provider_config(root, &own).unwrap();
        assert!(!link(root, &chose, Linking::Following).unwrap());
        assert_eq!(default_model(root).as_deref(), Some("mistral"));
        assert!(
            link(root, &picked, Linking::Chosen).unwrap(),
            "asked for, the computer's choice is the workspace's whatever it ran on"
        );
        assert_eq!(default_model(root).as_deref(), Some("qwen3"));
    }

    /// A model a person's computer runs is kept in the workspace under that device's key, with
    /// no address the host would call: the device serves it, and the slots the pane chose run on
    /// it. A later choice takes the device's earlier provider out of the workspace.
    #[test]
    fn a_devices_model_is_kept_under_its_key_and_a_later_choice_replaces_it() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let key = hex::encode([7; 32]);
        let choice = |profile: &str, model: &str| ComputerChoice {
            providers: vec![ComputerProvider {
                id: profile.to_owned(),
                name: "Ollama".to_owned(),
                protocol: SurfaceProtocol::OpenAiCompatible,
                endpoint: "http://127.0.0.1:11434/v1".to_owned(),
                models: vec!["llama3.2".to_owned(), "qwen3".to_owned()],
                default_model: Some(model.to_owned()),
            }],
            default: Some(ChosenModel {
                kind: None,
                provider: profile.to_owned(),
                model: model.to_owned(),
            }),
            kinds: vec![ChosenModel {
                kind: Some("task".to_owned()),
                provider: profile.to_owned(),
                model: model.to_owned(),
            }],
        };
        assert!(serve_choice(root, (&key, "Pixel"), &choice("ollama", "llama3.2")).unwrap());
        let models = provider_config(root);
        assert_eq!(models.default_profile.as_deref(), Some("ollama"));
        let profile = models
            .profiles
            .iter()
            .find(|profile| profile.id == "ollama")
            .expect("the device's provider is kept");
        assert_eq!(profile.device.as_deref(), Some(key.as_str()));
        assert_eq!(profile.device_label.as_deref(), Some("Pixel"));
        assert_eq!(profile.location, EndpointLocation::Device);
        assert_eq!(profile.default_model.as_deref(), Some("llama3.2"));
        assert!(
            models
                .interaction_models
                .get("task")
                .is_some_and(|chosen| chosen.model == "llama3.2"),
            "the slots the pane chose run on it"
        );

        // The pane's next choice under another id: the device's earlier provider is taken out,
        // so the workspace never keeps one this device no longer serves.
        assert!(serve_choice(root, (&key, "Pixel"), &choice("ollama-2", "qwen3")).unwrap());
        let models = provider_config(root);
        assert!(
            !models.profiles.iter().any(|profile| profile.id == "ollama"),
            "the earlier provider is taken out: {models:?}"
        );
        let profile = models
            .profiles
            .iter()
            .find(|profile| profile.id == "ollama-2")
            .expect("the device's new provider is kept");
        assert_eq!(profile.default_model.as_deref(), Some("qwen3"));
        assert_eq!(models.default_profile.as_deref(), Some("ollama-2"));
    }

    /// Only a loopback model is one a device serves to a workspace kept elsewhere: a hosted or
    /// network address is no model this device runs, and a member's ask never makes it call one.
    #[test]
    fn no_address_but_a_loopback_one_is_a_model_a_device_serves() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let elsewhere = |endpoint: &str| ComputerChoice {
            providers: vec![ComputerProvider {
                id: "model".to_owned(),
                name: "Model".to_owned(),
                protocol: SurfaceProtocol::OpenAiCompatible,
                endpoint: endpoint.to_owned(),
                models: vec!["gpt".to_owned()],
                default_model: None,
            }],
            ..ComputerChoice::default()
        };
        for endpoint in ["https://api.openai.com/v1", "http://192.168.1.20:8000/v1"] {
            assert!(
                serve_choice(root, (&hex::encode([7; 32]), "Pixel"), &elsewhere(endpoint)).is_err(),
                "{endpoint} is no model on this computer"
            );
            assert!(provider_config(root).profiles.is_empty());
        }
        assert!(
            serve_choice(
                root,
                (&hex::encode([7; 32]), "Pixel"),
                &elsewhere("http://127.0.0.1:11434/v1")
            )
            .is_ok(),
            "a loopback model is served"
        );
    }
}
