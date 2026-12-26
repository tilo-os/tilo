//! A profile choice belongs to the owner device which asked for it. It is
//! consumed by the first full scan, never by a timer or an update. Once the
//! first batch is sealed, the remaining batches need no process-local hint.
use super::{
    DeviceContextStore, MAX_DEVICES, ONBOARDING_HOLD_TTL_MS, PersonServices, initial::State,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Requester {
    workspace: String,
    signer: [u8; 32],
}

/// Kept only in the sealed staging slot. A completed transfer records the
/// signer on its Fresh attempt and uses the ordinary profile bit thereafter.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) struct Selection {
    pub signer: [u8; 32],
    // The deadline identifies the request we bound while it was live.
    // It isn't a deadline for finishing this same signed transfer.
    until: Option<i64>,
}

impl Selection {
    pub(super) fn selected(self) -> bool {
        self.until.is_some()
    }

    pub(super) fn for_scan(self, device: &str, single: bool) -> FullScan<'_> {
        FullScan {
            device,
            selection: self,
            single,
        }
    }
}

/// Multipart scans already consumed their request at the first successful
/// seal. Their completion must leave any later request alone.
#[derive(Clone, Copy)]
pub(super) struct FullScan<'a> {
    pub device: &'a str,
    pub selection: Selection,
    pub single: bool,
}

impl PersonServices {
    pub(super) fn scan_selection(
        &self,
        person: &[u8; 32],
        workspace: &str,
        signer: [u8; 32],
    ) -> Selection {
        let key = Requester {
            workspace: workspace.to_owned(),
            signer,
        };
        let until = self.inner.device_context_runtime.with(person, |e, now| {
            e.profile_requests.retain(|_, until| *until > now);
            e.profile_requests.get(&key).copied()
        });
        Selection { signer, until }
    }

    /// The section lock serializes holds with both parts of this operation.
    /// A failed write leaves the request available to retry that same upload.
    pub(super) fn consume_selection(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        selection: Selection,
    ) {
        let Some(workspace) = workspace else {
            return;
        };
        let key = Requester {
            workspace: workspace.to_owned(),
            signer: selection.signer,
        };
        self.inner.device_context_runtime.with(person, |e, _| {
            if e.profile_requests.get(&key).copied() == selection.until {
                e.profile_requests.remove(&key);
            }
        });
    }

    fn select_fresh_profile(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        device: &super::DeviceSummary,
        signer: [u8; 32],
    ) -> Result<(), String> {
        let mut next = state.clone();
        let attempt = next
            .upload_attempts
            .get_mut(&state.input_version(device))
            .filter(|a| a.state == State::Fresh && !a.legacy && device.distillation_pending)
            .ok_or(super::ERR_STALE_ANALYSIS)?;
        if !attempt.profile {
            attempt.profile = true;
            attempt.profile_sender = Some(signer);
            // Retire any pre-handoff worker and its local refusal cache.
            attempt.id = uuid::Uuid::new_v4().to_string();
            self.write_context_metadata(person, state, next)?;
        }
        Ok(())
    }

    /// The low-level model fixtures have no device link. Select their
    /// specific upload explicitly instead of giving the UI hold authority.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn pending_fixture_profile(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> Option<super::PendingDeviceDistillation> {
        let pending = self
            .person_pending_device_distillation(person, workspace)
            .await?;
        let guard = self
            .device_distillation_write(person, &pending)
            .await
            .ok()?;
        let state = self.load_device_context_store(person).ok()?;
        let device = state.devices.get(&pending.device_id)?;
        self.select_fresh_profile(person, &state, device, self.device_cert().device_public_key)
            .ok()?;
        drop(guard);
        self.person_pending_device_distillation(person, workspace)
            .await
    }

    pub(super) fn select_profile(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        workspace: String,
        signer: [u8; 32],
        held: bool,
    ) -> Result<(), String> {
        let key = Requester { workspace, signer };
        // A hold after a completed upload can select one exact, still unsent
        // scan. An older host's receipt alone cannot establish its signer.
        let mut candidates = state.devices.values().filter(|device| {
            device.distillation_pending
                && state.attempt(device).is_some_and(|a| {
                    a.state == State::Fresh
                        && !a.legacy
                        && a.workspace.as_ref() == Some(&key.workspace)
                        && a.profile_sender == Some(signer)
                })
        });
        let mut waiting = held;
        if held && let Some(device) = candidates.next() {
            if candidates.next().is_some() {
                return Err("More than one scan is waiting for review.".to_owned());
            }
            waiting = false;
            self.select_fresh_profile(person, state, device, signer)?;
        }
        self.inner.device_context_runtime.with(person, |e, now| {
            e.profile_requests.retain(|_, until| *until > now);
            if waiting {
                if e.profile_requests.len() >= MAX_DEVICES && !e.profile_requests.contains_key(&key)
                {
                    return Err("Too many devices are preparing scans.".to_owned());
                }
                e.profile_requests
                    .insert(key, now.saturating_add(ONBOARDING_HOLD_TTL_MS));
            } else {
                e.profile_requests.remove(&key);
            }
            Ok(())
        })
    }
}
