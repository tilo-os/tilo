//! Bind a private, one-call review to the settings the provider will actually
//! be asked with. The binding contains no vault material. A policy change is
//! checked by the normal resolver both at review and when answering.

use accounts::vault_items::Place;
pub use agent_provider_config::ModelCapacity as ProfileLimits;
use agent_provider_config::{EndpointLocation, ProviderConfig, wire};

use super::{Interaction, ModelAnswerer, ModelDescriptor, ModelRefusal, ProviderProfile, Resolved};

/// The selected model, the origin of the provider request, and a digest of
/// the full selection, including the parts of its URL we never display.
pub struct ModelReview {
    pub profile_limits: Option<ProfileLimits>,
    pub model: ModelDescriptor,
    pub destination: String,
    pub binding: blake3::Hash,
}

impl Resolved {
    pub(super) fn profile_limits(&self) -> Option<ProfileLimits> {
        let mut capacity = self
            .profile
            .verified_capacity(&self.model.id)?
            .within_listing(&self.model);
        if let Some(limits) = &self.model.request_limits {
            if let Some(context) = limits.runtime_context_tokens {
                capacity.context = capacity.context.min(context);
            }
            capacity.output = capacity.output.min(limits.max_output_tokens);
        }
        Some(capacity)
    }
}

impl ModelAnswerer {
    /// Look up the exact selection without using a credential, reserving
    /// spend, or calling the provider. The returned answerer checks that
    /// selection again when it resolves the actual request. Like
    /// [`Self::linked`], this reads settings on the calling thread.
    pub fn reviewed(mut self) -> Result<(Self, ModelReview), ModelRefusal> {
        let resolved = self.read_choice(true)?;
        let review = resolved.review(self.kind)?;
        self.reviewed = Some(review.binding);
        Ok((self, review))
    }
}

impl Resolved {
    pub(super) fn review(&self, kind: Interaction) -> Result<ModelReview, ModelRefusal> {
        let unusable = || ModelRefusal::ChoiceUnusable {
            kind,
            provider: self.profile.display_label().to_owned(),
            model: self.model.id.clone(),
        };
        // A model relayed to a different device currently takes an ordinary
        // action argument and streams public items. It cannot carry this call.
        if self.profile.device.is_some()
            || self.profile.location == EndpointLocation::Device
            || self.profile.omit_params.iter().any(|field| {
                matches!(
                    field.as_str(),
                    "input"
                        | "instructions"
                        | "system"
                        | "store"
                        | "max_tokens"
                        | "max_completion_tokens"
                        | "max_output_tokens"
                )
            })
        {
            return Err(unusable());
        }
        let destination = Place::parse(&wire::url(&self.profile))
            .ok()
            .filter(Place::is_web)
            .ok_or_else(unusable)?;
        let selection = serde_json::to_vec(&(kind.id(), &self.profile, &self.model))
            .map_err(|_| ModelRefusal::SettingsUnreadable)?;
        Ok(ModelReview {
            profile_limits: self.profile_limits(),
            model: self.model.clone(),
            destination: destination.as_str().to_owned(),
            binding: blake3::hash(&selection),
        })
    }
}

/// A name in the assistant's settings selects a model of this provider
/// only. Other callers may still use their existing cross-provider lookup.
pub(super) fn exact_selection<'a>(
    config: &'a ProviderConfig,
    provider: &str,
    model: &str,
) -> Option<(&'a ProviderProfile, &'a ModelDescriptor)> {
    let on = || config.profiles.iter().filter(|profile| profile.enabled);
    let profile = on()
        .find(|profile| profile.id.eq_ignore_ascii_case(provider))
        .or_else(|| on().find(|profile| profile.display_label().eq_ignore_ascii_case(provider)))?;
    let found = profile
        .models
        .iter()
        .find(|offered| super::model_matches(offered, model))?;
    Some((profile, found))
}
