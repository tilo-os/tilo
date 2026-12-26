//! A clear is a boundary for subsequent deliveries, even when the only bytes
//! were still staged. It is not, on its own, a new input for paid analysis.
//!
//! Older clients can continue a surviving selection with a previously
//! authenticated writer. A pre-upgrade slot alone cannot establish one.
//! A refusal must leave the client pending. Restoring a source needs a
//! deliberate full scan carrying the owner's original status observation
//! on every part.
use super::{
    ContextSource, DeviceContextStore, DeviceSummary, ERR_META_UNAVAILABLE, SyncDeviceContext,
};
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

/// Only live slots carry proof of continuity. Never retain a device id, a
/// signer or an evidence digest as a tombstone after forgetting the slot.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Slot {
    // Preserve the exact encoding used by historical analysis receipts.
    Legacy(bool),
    Live {
        alternate: bool,
        writer: Option<Writer>,
        continued: Vec<ContextSource>,
        lifetime: u64,
        published: u64,
    },
}

/// The workspace and the authenticated signing device, never the device
/// label supplied in a scan. The enclosing store is already per person.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct Writer([u8; 32]);

impl Writer {
    pub(super) fn new(workspace: &str, signer: &[u8; 32]) -> Self {
        let mut h = blake3::Hasher::new_derive_key("tilo device context live writer v1");
        h.update(signer);
        h.update(workspace.as_bytes());
        Self(*h.finalize().as_bytes())
    }
}

impl Slot {
    pub(super) fn alternate(&self) -> bool {
        match self {
            Self::Legacy(value)
            | Self::Live {
                alternate: value, ..
            } => *value,
        }
    }

    pub(super) fn switch(&mut self, value: bool) {
        match self {
            Self::Legacy(slot)
            | Self::Live {
                alternate: slot, ..
            } => *slot = value,
        }
    }

    pub(super) fn written_by(&self, writer: Option<Writer>) -> bool {
        writer.is_some() && matches!(self, Self::Live {writer: prior, ..} if *prior == writer)
    }

    pub(super) fn publication(&self, writer: Writer) -> Option<u64> {
        match self {
            Self::Live {
                writer: Some(prior),
                published,
                ..
            } if writer == *prior => Some(*published),
            _ => None,
        }
    }

    pub(super) fn publish(&mut self, generation: u64) {
        if let Self::Live { published, .. } = self {
            *published = generation;
        }
    }

    fn lifetime(&self) -> u64 {
        match self {
            Self::Legacy(_) => 0,
            Self::Live { lifetime, .. } => *lifetime,
        }
    }
}

fn selected(device: &DeviceSummary, source: ContextSource) -> bool {
    device.enabled_sources.contains(&source) && device.present_sources.contains(&source)
}

impl DeviceContextStore {
    pub(super) fn protected(&self, source: ContextSource) -> bool {
        self.withdrawn_at.contains_key(&source) || self.scan_withdrawals.contains_key(&source)
    }

    pub(super) fn has_withdrawals(&self) -> bool {
        !self.withdrawn_at.is_empty() || !self.scan_withdrawals.is_empty()
    }

    pub(super) fn continued(
        &self,
        id: &str,
        writer: Option<Writer>,
        source: ContextSource,
    ) -> bool {
        self.slots.get(id).is_some_and(|slot| {
            slot.written_by(writer)
                && matches!(slot, Slot::Live {continued, ..} if continued.contains(&source))
        }) && self.devices.get(id).is_some_and(|d| selected(d, source))
    }

    /// Expose a conditional base for the live selection. Leave the actual
    /// sealed digest, graph provenance, analysis receipts and claims alone.
    pub(super) fn base(&self, device: &DeviceSummary) -> String {
        let lifetime = self.slots.get(&device.device_id).map_or(0, Slot::lifetime);
        if lifetime == 0 {
            return device.content_hash.clone();
        }
        let mut h = blake3::Hasher::new_derive_key("tilo device context restored base v1");
        h.update(&lifetime.to_le_bytes());
        h.update(device.content_hash.as_bytes());
        h.finalize().to_hex().to_string()
    }

    pub(super) fn expose_base(&self, device: &mut DeviceSummary) {
        let base = self.base(device);
        if device.distilled_hash == device.content_hash {
            device.distilled_hash.clone_from(&base);
        }
        device.content_hash = base;
    }

    pub(super) fn prepare_scan(
        &mut self,
        args: &SyncDeviceContext,
        present: &[ContextSource],
        writer: Option<Writer>,
    ) -> Result<(), String> {
        let id = &args.device_id;
        let prior = self.slots.get(id);
        let mut lifetime = prior.map_or(0, Slot::lifetime);
        if writer.is_none() && prior.is_none_or(|s| matches!(s, Slot::Legacy(_))) {
            return Ok(());
        }
        let mut continued = Vec::new();
        for source in ContextSource::ALL {
            if !args.enabled_sources.contains(&source) {
                continue;
            }
            if !self.protected(source) || self.continued(id, writer, source) {
                if present.contains(&source) {
                    continued.push(source);
                }
            } else if prior.is_none_or(|s| !s.written_by(writer))
                || self
                    .devices
                    .get(id)
                    .is_none_or(|d| !d.enabled_sources.contains(&source))
                || (present.contains(&source)
                    && self.devices.get(id).is_none_or(|d| !selected(d, source)))
            {
                // Stay in this lifetime through every subsequent update, even
                // if those updates eventually reproduce the original bytes.
                lifetime = self
                    .publication
                    .generation
                    .checked_add(1)
                    .ok_or(ERR_META_UNAVAILABLE)?;
            }
        }
        let slot = Slot::Live {
            alternate: self.alternate(id),
            writer,
            continued,
            lifetime,
            published: writer
                .and_then(|w| prior?.publication(w))
                .unwrap_or_default(),
        };
        self.slots.insert(id.clone(), slot);
        Ok(())
    }
}
