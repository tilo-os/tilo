//! Whole-section uploads into a person's sealed store. A staged upload is never
//! a source for a read, a search, knowledge seeding, or a model turn.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tilo_actions::remote::person_device_context::{
    ContextSource, DeviceContextSections, MAX_DEVICES, MAX_HASH_BYTES, MAX_TRANSFER_BATCHES,
    PARTIAL_UPLOAD_HASH, SyncDeviceContext, is_valid_device_id,
};

use super::{DeviceContextStore, MAX_DEVICE_SECTIONS_BYTES, PersonServices, merge_sections};

const OUT_OF_SEQUENCE: &str = "The device context upload is incomplete. Restart the upload.";
const CONFLICT: &str = "A device context batch changed. Restart the upload.";
pub(super) const STALE_BASE: &str =
    "The device context changed. Refresh it before sending more changes.";

/// Fingerprints of the batches last committed by a device, including their
/// workspace. A lost final reply can be retried without publishing twice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Receipt {
    /// Conditional single-batch updates have no wire transfer id. Their exact
    /// request fingerprint, including workspace and base, identifies a retry.
    id: String,
    batches: Vec<String>,
}

impl Receipt {
    fn replay(&self, index: usize, digest: &str) -> Result<bool, String> {
        match self.batches.get(index) {
            Some(seen) if seen == digest => Ok(true),
            Some(_) => Err(CONFLICT.to_owned()),
            None => Ok(false),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Upload {
    workspace: Option<String>,
    /// The previously committed data this delta applies to.
    base: Option<String>,
    first: SyncDeviceContext,
    receipt: Receipt,
}

fn digest(workspace: Option<&str>, part: &SyncDeviceContext) -> Result<String, String> {
    let bytes = serde_json::to_vec(&(workspace, part)).map_err(|e| e.to_string())?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

/// The content digest covers the sections, not the enabled sources. A source
/// withdrawal can restore the same bytes as an older snapshot. A delta cannot
/// use that coincidence to turn the withdrawn source back on.
fn delta_base(
    current: &DeviceContextStore,
    args: &SyncDeviceContext,
) -> Result<Option<String>, String> {
    let previous = current.devices.get(&args.device_id);
    if let Some(expected) = &args.base_hash {
        let Some(device) = previous else {
            return Err(STALE_BASE.to_owned());
        };
        if expected.trim().is_empty()
            || expected.len() > MAX_HASH_BYTES
            || expected != &device.content_hash
            || ContextSource::ALL.into_iter().any(|source| {
                let enabled = device.enabled_sources.contains(&source);
                enabled != args.enabled_sources.contains(&source)
                    || (!enabled && supplied(&args.sections, source))
            })
        {
            return Err(STALE_BASE.to_owned());
        }
    }
    Ok(previous.map(|d| d.content_hash.clone()))
}

fn supplied(sections: &DeviceContextSections, source: ContextSource) -> bool {
    match source {
        ContextSource::Profile => sections.profile.is_some(),
        ContextSource::Contacts => sections.contacts.is_some(),
        ContextSource::Calendar => sections.calendar.is_some(),
        ContextSource::Reminders => sections.reminders.is_some(),
        ContextSource::Messages => sections.messages.is_some(),
        ContextSource::Notes => sections.notes.is_some(),
        ContextSource::Mail => sections.mail.is_some(),
        ContextSource::Browsing => sections.browsing.is_some(),
        ContextSource::Apps => sections.apps.is_some(),
        ContextSource::Files => sections.files.is_some() || sections.ai_chats.is_some(),
    }
}

fn already_committed(
    current: &DeviceContextStore,
    args: &SyncDeviceContext,
    partial: bool,
    hash: &str,
) -> Result<bool, String> {
    let Some(part) = &args.transfer else {
        if args.base_hash.is_some() && partial {
            return Err(OUT_OF_SEQUENCE.to_owned());
        }
        return Ok(args.base_hash.is_some()
            && current
                .receipts
                .get(&args.device_id)
                .is_some_and(|receipt| {
                    receipt.id.is_empty()
                        && matches!(receipt.batches.as_slice(), [seen] if seen == hash)
                }));
    };
    if !is_valid_device_id(&part.id)
        || !(2..=MAX_TRANSFER_BATCHES).contains(&part.count)
        || part.index >= part.count
        || partial != (part.index.saturating_add(1) < part.count)
        || (part.index > 0 && args.clear_disabled)
        || args.sections == DeviceContextSections::default()
    {
        return Err(OUT_OF_SEQUENCE.to_owned());
    }
    if let Some(receipt) = current.receipts.get(&args.device_id)
        && receipt.id == part.id
    {
        if !receipt.replay(part.index as usize, hash)? {
            return Err(CONFLICT.to_owned());
        }
        return Ok(true);
    }
    Ok(false)
}

fn overlap(first: &DeviceContextSections, next: &DeviceContextSections) -> bool {
    macro_rules! overlapping {
        ($($field:ident),+) => {
            $(first.$field.is_some() && next.$field.is_some())||+
        };
    }
    for_section_fields!(overlapping)
}

impl PersonServices {
    pub(super) fn uploads_dir(&self, person: &[u8; 32]) -> PathBuf {
        self.device_context_blob_dir(person).join("uploads")
    }

    fn stage_upload(&self, person: &[u8; 32], name: &str, upload: &Upload) -> Result<(), String> {
        let dir = self.uploads_dir(person);
        // A device can replace its own unfinished upload. Bound even the
        // devices that have not yet committed anything, including on restart.
        if !dir
            .join(format!("{name}.enc"))
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            let slots = match std::fs::read_dir(&dir) {
                Ok(entries) => entries
                    .filter(|entry| {
                        entry
                            .as_ref()
                            .is_ok_and(|e| e.path().extension().is_some_and(|s| s == "enc"))
                    })
                    .take(MAX_DEVICES)
                    .count(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
                Err(e) => return Err(e.to_string()),
            };
            if slots >= MAX_DEVICES {
                return Err("Too many unfinished device context uploads.".to_owned());
            }
        }
        let bytes = serde_json::to_vec(upload).map_err(|e| e.to_string())?;
        accounts::sealed_blob::write(
            &dir,
            &self.device_context_key(person),
            name,
            &bytes,
            MAX_DEVICE_SECTIONS_BYTES,
        )
    }

    /// Return a complete update, or leave the current snapshot alone on a
    /// non-final batch or a retry. The caller holds the person's section lock.
    pub(super) fn receive_context(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        current: &DeviceContextStore,
        args: SyncDeviceContext,
    ) -> Result<Option<(SyncDeviceContext, Option<Receipt>)>, String> {
        let name = super::blob_name(&args.device_id);
        let partial = args.content_hash.trim() == PARTIAL_UPLOAD_HASH;
        let tagged = args.transfer.as_ref();
        if args.base_hash.is_some() && args.clear_disabled {
            return Err("A context delta cannot clear disabled sources.".to_owned());
        }
        let hash = if tagged.is_some() || args.base_hash.is_some() {
            digest(workspace, &args)?
        } else {
            String::new()
        };
        // A successful commit normally changes the base. Recognize its exact
        // receipt before comparing the client's prior revision to the new one.
        if already_committed(current, &args, partial, &hash)? {
            return Ok(None);
        }
        let base = delta_base(current, &args)?;
        let mut upload: Option<Upload> = accounts::sealed_blob::read(
            &self.uploads_dir(person),
            &self.device_context_key(person),
            &name,
            MAX_DEVICE_SECTIONS_BYTES,
        )?
        .map(|bytes| {
            serde_json::from_slice(&bytes)
                .map_err(|_| "Could not decode the unfinished device context upload.".to_owned())
        })
        .transpose()?;
        if let Some(part) = tagged {
            if let Some(staged) = &upload
                && staged.receipt.id == part.id
            {
                let index = part.index as usize;
                if staged.receipt.replay(index, &hash)? {
                    return Ok(None);
                }
                if index != staged.receipt.batches.len()
                    || staged
                        .first
                        .transfer
                        .as_ref()
                        .is_none_or(|t| t.count != part.count)
                    || staged.workspace.as_deref() != workspace
                    || staged.base != base
                    || staged.first.base_hash != args.base_hash
                    || staged.first.device_id != args.device_id
                    || staged.first.platform != args.platform
                    || staged.first.os_version != args.os_version
                    || staged.first.device_name != args.device_name
                    || staged.first.enabled_sources != args.enabled_sources
                    || overlap(&staged.first.sections, &args.sections)
                {
                    return Err(OUT_OF_SEQUENCE.to_owned());
                }
            } else if part.index == 0 {
                upload = None;
            } else {
                return Err(OUT_OF_SEQUENCE.to_owned());
            }
        } else if upload.as_ref().is_some_and(|u| {
            // Legacy senders have no upload id. Their first full batch is
            // marked clearDisabled. A repeated section restarts a delta.
            u.first.transfer.is_some()
                || args.base_hash.is_some()
                || args.clear_disabled
                || u.workspace.as_deref() != workspace
                || u.base != base
                || u.first.enabled_sources != args.enabled_sources
                || overlap(&u.first.sections, &args.sections)
        }) {
            upload = None;
        }
        let mut update = if let Some(mut u) = upload {
            merge_sections(&mut u.first.sections, &args.sections, &[], false);
            u.first.content_hash = args.content_hash;
            u
        } else {
            let id = tagged.map_or_else(String::new, |p| p.id.clone());
            Upload {
                workspace: workspace.map(str::to_owned),
                base,
                first: args,
                receipt: Receipt {
                    id,
                    batches: Vec::new(),
                },
            }
        };
        if update.receipt.batches.len() >= MAX_TRANSFER_BATCHES as usize {
            return Err(OUT_OF_SEQUENCE.to_owned());
        }
        update.receipt.batches.push(hash);
        if partial {
            self.stage_upload(person, &name, &update)?;
            return Ok(None);
        }
        let receipt = (update.first.transfer.is_some() || update.first.base_hash.is_some())
            .then_some(update.receipt);
        Ok(Some((update.first, receipt)))
    }
}
