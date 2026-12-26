//! Whole-section uploads into a person's sealed store. A staged upload is never
//! a source for a read, a search, knowledge seeding, or a model turn.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tilo_actions::remote::person_device_context::{
    AnalysisHold, ContextSource, DeviceContextSections, MAX_DEVICES, MAX_HASH_BYTES,
    MAX_TRANSFER_BATCHES, PARTIAL_UPLOAD_HASH, SyncDeviceContext, is_valid_device_id,
};

use super::scans::{Slot, Writer};
use super::selection::Selection;
use super::{DeviceContextStore, MAX_DEVICE_SECTIONS_BYTES, PersonServices, merge_sections};

const OUT_OF_SEQUENCE: &str = "The device context upload is incomplete. Restart the upload.";
const CONFLICT: &str = "A device context batch changed. Restart the upload.";
pub(super) const STALE_SCAN: &str =
    "This scan cannot restore removed sources. Start a new scan with an updated client.";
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
    /// A complete, untagged Mac scan. Never infer this from an empty id:
    /// that is also the encoding of an older conditional update.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) whole: bool,
    /// Reconstruct the original signed batches for this live receipt. A clear
    /// removes the receipt with the upload, including its initial observation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scan_revision: Option<String>,
}

/// The Swift sender includes these non-optional defaults in its sorted
/// JSON hash. The Rust wire format elides them when sealing the sections.
/// Restore the sender's single canonical shape for this comparison only.
fn mac_scan_defaults(fields: &mut serde_json::Map<String, serde_json::Value>) {
    use serde_json::{Value, json};
    fn fill(value: &mut Value, names: &[&str], default: &Value) {
        if let Some(object) = value.as_object_mut() {
            for &name in names {
                object.entry(name).or_insert_with(|| default.clone());
            }
        }
    }
    if let Some(profile) = fields.get_mut("profile") {
        fill(profile, &["walletSignals", "devAuth"], &json!([]));
        fill(
            profile,
            &["longitudinalReport", "companySignals"],
            &json!(""),
        );
        if let Some(bindings) = profile.get_mut("devAuth").and_then(Value::as_array_mut) {
            for binding in bindings {
                fill(binding, &["places"], &json!([]));
                fill(binding, &["vaultRef"], &json!(""));
            }
        }
    }
    if let Some(mail) = fields.get_mut("mail").and_then(Value::as_array_mut) {
        for item in mail {
            fill(item, &["snippet", "direction", "body"], &json!(""));
        }
    }
    if let Some(files) = fields.get_mut("files").and_then(Value::as_array_mut) {
        for item in files {
            fill(
                item,
                &["branch", "remoteUrl", "readmeExcerpt", "localPath"],
                &json!(""),
            );
            fill(item, &["stack", "recentCommits"], &json!([]));
            fill(
                item,
                &[
                    "dirtyFiles",
                    "unpushedCommits",
                    "cleanFileCount",
                    "cleanBytes",
                ],
                &json!(0),
            );
        }
    }
    if let Some(calendar) = fields.get_mut("calendar").and_then(Value::as_object_mut) {
        calendar.retain(|_, v| !v.is_null());
    }
}

impl Receipt {
    // A failed multipart proof alone says nothing about its cause.
    pub(super) fn is_conditional_update(&self) -> bool {
        !self.whole
            && self.id.is_empty()
            && matches!(self.batches.as_slice(), [digest] if blake3::Hash::from_hex(digest).is_ok())
    }

    pub(super) fn part_count(&self) -> usize {
        self.batches.len()
    }

    /// For a full Mac scan, match the *entire*
    /// original receipt. An enabled section omitted on sync can still be in
    /// the merged store, so a matching first batch alone proves too little.
    pub(super) fn proves_full_transfer(
        &self,
        workspace: &str,
        device: &super::DeviceSummary,
        load: impl FnOnce() -> Result<DeviceContextSections, String>,
    ) -> Result<bool, String> {
        use sha2::{Digest as _, Sha256};
        use tilo_actions::remote::person_device_context::DeviceContextTransfer;
        let count = self.batches.len();
        let valid_transfer = if self.whole {
            count == 1 && self.id.is_empty()
        } else {
            (2..=MAX_TRANSFER_BATCHES as usize).contains(&count) && is_valid_device_id(&self.id)
        };
        if !valid_transfer
            || device.platform != "macos"
            || !device
                .enabled_sources
                .is_sorted_by(|left, right| left.as_str() < right.as_str())
            || device
                .present_sources
                .iter()
                .any(|s| !device.enabled_sources.contains(s))
        {
            return Ok(false);
        }
        let Some((last, partial)) = self.batches.split_last() else {
            return Ok(false);
        };
        let sections = load()?;
        // MacCollectors.computeContentHash uses sorted JSON and the enabled
        // source names. Differences in encoding or omitted fields fail closed.
        let mut value = serde_json::to_value(&sections).map_err(|e| e.to_string())?;
        let Some(fields) = value.as_object_mut() else {
            return Ok(false);
        };
        fields.retain(|_, v| !v.is_null());
        mac_scan_defaults(fields);
        if fields.len() < count || sections.present_sources() != device.present_sources {
            return Ok(false);
        }
        value.sort_all_objects();
        let bytes = serde_json::to_string(&value)
            .map_err(|e| e.to_string())?
            .replace('/', "\\/");
        let sources = device
            .enabled_sources
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let final_hash = hex::encode(
            Sha256::new()
                .chain_update(bytes)
                .chain_update(sources)
                .finalize(),
        );
        let mut batch = SyncDeviceContext {
            device_id: device.device_id.clone(),
            device_name: device.device_name.clone(),
            platform: device.platform.clone(),
            os_version: device.os_version.clone(),
            content_hash: PARTIAL_UPLOAD_HASH.to_owned(),
            enabled_sources: device.enabled_sources.clone(),
            clear_disabled: true,
            sections: DeviceContextSections::default(),
            base_hash: None,
            scan_revision: self.scan_revision.clone(),
            transfer: (!self.whole).then_some(DeviceContextTransfer {
                id: self.id.clone(),
                index: 0,
                count: u32::try_from(count).map_err(|_| CONFLICT)?,
            }),
        };
        if !matches_prefix(workspace, &mut batch, sections, partial)? {
            return Ok(false);
        }
        batch.content_hash = final_hash;
        Ok(batch.sections != DeviceContextSections::default()
            && digest(Some(workspace), &batch)? == *last)
    }

    fn replay(&self, index: usize, digest: &str) -> Result<bool, String> {
        match self.batches.get(index) {
            Some(seen) if seen == digest => Ok(true),
            Some(_) => Err(CONFLICT.to_owned()),
            None => Ok(false),
        }
    }
}

// Leave the unmatched tail in the batch. For the committed scan it must
// be exactly the final part. For a sealed prefix it must be empty.
fn matches_prefix(
    workspace: &str,
    batch: &mut SyncDeviceContext,
    sections: DeviceContextSections,
    mut remaining: &[String],
) -> Result<bool, String> {
    // The sender packs whole sections in declaration order. Advance only
    // on an exact original partial digest. At most eleven prefixes.
    macro_rules! prefix {
        ($($field:ident),+) => {$(
            if let Some(value) = sections.$field {
                batch.sections.$field = Some(value);
                if let Some((expected, rest)) = remaining.split_first()
                    && digest(Some(workspace), batch)? == *expected {
                    remaining = rest;
                    batch.sections = DeviceContextSections::default();
                    batch.clear_disabled = false;
                    let transfer = batch.transfer.as_mut().ok_or(CONFLICT)?;
                    transfer.index = transfer.index.checked_add(1).ok_or(CONFLICT)?;
                }
            }
        )+};
    }
    for_section_fields!(prefix);
    Ok(remaining.is_empty())
}

#[derive(Serialize, Deserialize)]
struct Upload {
    workspace: Option<String>,
    /// The prior device base. A revised Mac prefix can also bind the
    /// active primary and eligible independent writers to this same check.
    base: Option<String>,
    first: SyncDeviceContext,
    receipt: Receipt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<Selection>,
    // Non-profile transfers have no Selection. Bind their first part to
    // the same verified device without making a profile choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sender: Option<[u8; 32]>,
}

pub(super) struct Completed {
    pub args: SyncDeviceContext,
    pub receipt: Option<Receipt>,
    pub selection: Option<Selection>,
    pub writer: Option<Writer>,
}

fn check_sender(
    current: &DeviceContextStore,
    upload: Option<&Upload>,
    device_id: &str,
    workspace: Option<&str>,
    signer: Option<[u8; 32]>,
) -> Result<(), String> {
    // A claimed device or transfer id cannot hand off another owner's
    // staged or committed selection, even with byte-identical input.
    if upload.is_some_and(|u| {
        u.signer()
            .is_some_and(|s| Some(s) != signer || u.workspace.as_deref() != workspace)
    }) || current
        .devices
        .get(device_id)
        .and_then(|d| current.attempt(d))
        .is_some_and(|a| {
            a.profile_sender.is_some()
                && (a.profile_sender != signer || a.workspace.as_deref() != workspace)
        })
    {
        return Err(OUT_OF_SEQUENCE.to_owned());
    }
    Ok(())
}

/// Short-lived reads under the section lock. Only the signed revision
/// travels with the scan. The primary is never accepted from a client.
pub(super) struct Observation {
    pub revision: String,
    pub primary: Option<String>,
}

impl Upload {
    fn signer(&self) -> Option<[u8; 32]> {
        self.selection.map(|s| s.signer).or(self.sender)
    }

    fn writer(&self) -> Option<Writer> {
        Some(Writer::new(self.workspace.as_deref()?, &self.signer()?))
    }

    fn same_transfer(&self, workspace: Option<&str>, args: &SyncDeviceContext) -> bool {
        self.workspace.as_deref() == workspace
            && self.first.transfer.as_ref().map(|t| t.count)
                == args.transfer.as_ref().map(|t| t.count)
            && self.first.base_hash == args.base_hash
            && self.first.device_id == args.device_id
            && self.first.platform == args.platform
            && self.first.os_version == args.os_version
            && self.first.device_name == args.device_name
            && self.first.enabled_sources == args.enabled_sources
            && !overlap(&self.first.sections, &args.sections)
    }

    // A publisher retires the previous generation. Under the same lock as
    // ReviewDispatch::start, only a single unclaimed ordinary update may
    // cross this prefix. A prepared worker will then lose its old claim.
    fn matches_base(
        &self,
        state: &DeviceContextStore,
        base: Option<&str>,
        observation: Option<&Observation>,
    ) -> bool {
        let ordinary = self.base.as_deref() == base;
        if self.first.platform != "macos"
            || !self.first.clear_disabled
            || self.first.base_hash.is_some()
        {
            return ordinary;
        }
        let pending = state.devices.values().any(|d| {
            d.device_id != self.first.device_id && d.distillation_pending && d.platform == "ios"
        });
        if !pending && ordinary {
            // Includes historical prefixes with no independent writer proof.
            return true;
        }
        self.overlap_base(state, base, observation)
            .is_some_and(|bound| self.base.as_ref() == Some(&bound))
    }

    /// The sealed prefix binds the selection and authenticated writer, never
    /// the phone's content or its hash. A new label, different key or primary
    /// cannot stand in for the one present when the first part was sealed.
    fn overlap_base(
        &self,
        state: &DeviceContextStore,
        base: Option<&str>,
        observation: Option<&Observation>,
    ) -> Option<String> {
        let observation = observation?;
        let primary = observation.primary.as_deref()?;
        let transfer = self.first.transfer.as_ref()?;
        let mac = self.writer()?;
        if self.selection.is_none() || !state.review_attempts.is_empty() || state.single_review() {
            return None;
        }
        let mut phones = Vec::new();
        let mut pending = false;
        for device in state
            .devices
            .values()
            .filter(|d| d.device_id != self.first.device_id)
        {
            let id = &device.device_id;
            if device.platform != "ios" {
                if device.distillation_pending {
                    return None;
                }
                continue;
            }
            let Slot::Live {
                writer: Some(writer),
                published,
                ..
            } = state.slots.get(id)?
            else {
                return None;
            };
            let attempt = state.attempt(device)?;
            if *writer == mac || attempt.legacy || attempt.workspace != self.workspace {
                return None;
            }
            if device.distillation_pending {
                // A waiting phone at part zero cannot be its own prior proof.
                let (prior, sources) = attempt.reviewed.as_ref()?;
                if self.receipt.batches.is_empty()
                    || pending
                    || *published != state.publication.generation
                    || !state.dispatchable(device, self.workspace.as_deref())
                    || attempt.state != super::initial::State::Fresh
                    || attempt.profile
                    || attempt.profile_sender.is_some()
                    || attempt.eligibility.is_some()
                    || prior == &device.content_hash
                    || sources != &device.present_sources
                {
                    return None;
                }
                pending = true;
            } else if device.distilled_hash.is_empty()
                || device.distilled_hash != device.content_hash
            {
                return None;
            }
            phones.push((id, writer, &device.enabled_sources, &device.present_sources));
        }
        if phones.is_empty() {
            return None;
        }
        let mut hash = blake3::Hasher::new_derive_key("tilo context multipart base v1");
        hash.update(
            &serde_json::to_vec(&(&observation.revision, &transfer.id, base, primary, phones))
                .ok()?,
        );
        Some(hash.finalize().to_hex().to_string())
    }

    // Publication precedes removal of the penultimate batch. A crash in that
    // window can leave an authenticated prefix of the *committed* transfer.
    // Reconstruct its exact parts, including the first envelope. A shorter
    // prefix, another sender or an untagged upload is still unfinished.
    fn committed_prefix(mut self, workspace: &str, committed: &Receipt) -> Result<bool, String> {
        let Some((_, prefix)) = committed.batches.split_last() else {
            return Ok(false);
        };
        if self.workspace.as_deref() != Some(workspace)
            || committed.whole
            || self.receipt.whole
            || committed.id.is_empty()
            || self.receipt.id != committed.id
            || prefix.is_empty()
            || self.receipt.batches != prefix
        {
            return Ok(false);
        }
        let sections = std::mem::take(&mut self.first.sections);
        Ok(
            matches_prefix(workspace, &mut self.first, sections, prefix)?
                && self.first.sections == DeviceContextSections::default(),
        )
    }
}

fn digest(workspace: Option<&str>, part: &SyncDeviceContext) -> Result<String, String> {
    let bytes = serde_json::to_vec(&(workspace, part)).map_err(|e| e.to_string())?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

/// Require both the live base and the selection. A narrower snapshot
/// can have identical section bytes without authorizing the old scope.
fn delta_base(
    current: &DeviceContextStore,
    args: &SyncDeviceContext,
) -> Result<Option<String>, String> {
    let previous = current.devices.get(&args.device_id);
    let base = previous.map(|d| current.base(d));
    if let Some(expected) = &args.base_hash {
        let Some(device) = previous else {
            return Err(STALE_BASE.to_owned());
        };
        if expected.trim().is_empty()
            || expected.len() > MAX_HASH_BYTES
            || base.as_ref() != Some(expected)
            || ContextSource::ALL.into_iter().any(|source| {
                let enabled = device.enabled_sources.contains(&source);
                enabled != args.enabled_sources.contains(&source)
                    || (!enabled && supplied(&args.sections, source))
            })
        {
            return Err(STALE_BASE.to_owned());
        }
    }
    Ok(base)
}

fn includes(args: &SyncDeviceContext, source: ContextSource) -> bool {
    args.enabled_sources.contains(&source) || supplied(&args.sections, source)
}

fn check_scan(
    current: &DeviceContextStore,
    args: &SyncDeviceContext,
    observed: Option<&str>,
    writer: Option<Writer>,
) -> Result<(), String> {
    if let Some(revision) = args.scan_revision.as_deref() {
        return if args.base_hash.is_none() && Some(revision) == observed {
            Ok(())
        } else {
            Err(STALE_SCAN.to_owned())
        };
    }
    let scope = || {
        ContextSource::ALL
            .into_iter()
            .filter(|&s| includes(args, s))
    };
    if !scope().any(|s| current.protected(s)) {
        return Ok(());
    }
    let id = &args.device_id;
    if args.base_hash.is_some() {
        // delta_base also requires the exact live base and unchanged selection.
        if current
            .slots
            .get(id)
            .is_some_and(|slot| slot.written_by(writer))
        {
            return Ok(());
        }
        return Err(STALE_BASE.to_owned());
    }
    // A surviving device may continue its own uninterrupted selection.
    // Once restored, a source still needs an observation on every full
    // scan. An old unversioned delivery must never become valid again.
    if scope().all(|s| args.enabled_sources.contains(&s) && current.continued(id, writer, s)) {
        Ok(())
    } else {
        Err(STALE_SCAN.to_owned())
    }
}

pub(super) fn supplied(sections: &DeviceContextSections, source: ContextSource) -> bool {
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

fn is_whole_scan(args: &SyncDeviceContext) -> bool {
    args.transfer.is_none()
        && args.base_hash.is_none()
        && args.content_hash.trim() != PARTIAL_UPLOAD_HASH
        && args.clear_disabled
        && args.platform == "macos"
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
        return Ok((args.base_hash.is_some() || is_whole_scan(args))
            && current
                .receipts
                .get(&args.device_id)
                .is_some_and(|receipt| {
                    receipt.id.is_empty()
                        && receipt.whole == is_whole_scan(args)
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

// A provenance tag cannot release a held record on an otherwise
// identical scan. It remains part of every real receipt and digest.
fn contents(sections: &DeviceContextSections) -> serde_json::Result<serde_json::Value> {
    let mut value = serde_json::to_value(sections)?;
    if let Some(notes) = value
        .get_mut("notes")
        .and_then(serde_json::Value::as_array_mut)
    {
        for note in notes
            .iter_mut()
            .filter_map(serde_json::Value::as_object_mut)
        {
            note.remove("origin");
        }
    }
    Ok(value)
}

/// Compare only the evidence for the dispatch decision. Keep the actual
/// incoming origin on the sealed slot and on every signed batch digest.
pub(super) fn merge_scan(
    prior: &mut DeviceContextSections,
    args: &SyncDeviceContext,
) -> Result<bool, String> {
    let compare = prior
        .notes
        .as_ref()
        .zip(args.sections.notes.as_ref())
        .is_some_and(|(old, new)| {
            old.len() == new.len() && old.iter().zip(new).any(|(a, b)| a.origin != b.origin)
        });
    let before = compare
        .then(|| contents(prior))
        .transpose()
        .map_err(|e| e.to_string())?;
    merge_sections(
        prior,
        &args.sections,
        &args.enabled_sources,
        args.clear_disabled,
    );
    match before {
        Some(old) => Ok(old == contents(prior).map_err(|e| e.to_string())?),
        None => Ok(false),
    }
}

/// A changed transfer or device name is not permission to ship a held
/// section as part of a new upload. Check only at publication.
pub(super) fn retains_section(first: &DeviceContextSections, next: &DeviceContextSections) -> bool {
    fn meaningful<T: Default + PartialEq>(value: &T) -> bool {
        *value != T::default()
    }
    macro_rules! same {
        ($($field:ident),+) => {
            $(first.$field.as_ref().is_some_and(meaningful)
                && first.$field == next.$field)||+
        };
    }
    // A scan can append to or reorder a held list. Compare individual
    // records too, including lists nested inside a section such as calendar.
    fn records(value: &serde_json::Value, visit: &mut impl FnMut(blake3::Hash) -> bool) -> bool {
        match value {
            serde_json::Value::Object(fields) => fields.values().any(|v| records(v, visit)),
            serde_json::Value::Array(items) => items.iter().any(|item| {
                (item.is_object() && visit(blake3::hash(item.to_string().as_bytes())))
                    || records(item, visit)
            }),
            _ => false,
        }
    }
    if for_section_fields!(same) {
        return true;
    }
    let (Ok(first), Ok(next)) = (contents(first), contents(next)) else {
        // If the comparison is uncertain, keep the input isolated.
        return true;
    };
    let mut held = std::collections::HashSet::new();
    records(&first, &mut |key| {
        held.insert(key);
        false
    });
    records(&next, &mut |key| held.contains(&key))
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
    pub(super) async fn scan_primary(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        state: &DeviceContextStore,
        args: &SyncDeviceContext,
    ) -> Option<String> {
        if args.scan_revision.is_none()
            || args.platform != "macos"
            || args.transfer.is_none()
            || !state.devices.values().any(|d| d.platform == "ios")
        {
            return None;
        }
        self.analysis_host()
            .ok()?
            .profile_activation(workspace?, person)
            .await
            .ok()
    }

    pub(super) fn uploads_dir(&self, person: &[u8; 32]) -> PathBuf {
        self.device_context_blob_dir(person).join("uploads")
    }

    fn read_upload(&self, person: &[u8; 32], name: &str) -> Result<Option<Upload>, String> {
        accounts::sealed_blob::read(
            &self.uploads_dir(person),
            &self.device_context_key(person),
            name,
            MAX_DEVICE_SECTIONS_BYTES,
        )?
        .map(|bytes| {
            serde_json::from_slice(&bytes)
                .map_err(|_| "Could not decode the unfinished device context upload.".to_owned())
        })
        .transpose()
    }

    /// Inspect sealed staging under the publication lock. An early part
    /// declares the whole selection, including sections yet to arrive.
    /// The caller commits the boundary before unlinking these files.
    pub(super) fn withdrawn_uploads(
        &self,
        person: &[u8; 32],
        clear: &super::ClearDeviceContext,
        sources: &mut std::collections::BTreeSet<ContextSource>,
    ) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        let entries = match std::fs::read_dir(self.uploads_dir(person)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(names),
            Err(e) => return Err(e.to_string()),
        };
        let target = clear.device_id.as_deref().map(super::blob_name);
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().is_none_or(|s| s != "enc") {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or(OUT_OF_SEQUENCE)?;
            if target.as_deref().is_some_and(|id| id != name) {
                continue;
            }
            let upload = self.read_upload(person, name)?.ok_or(OUT_OF_SEQUENCE)?;
            let scan = &upload.first;
            if !is_valid_device_id(&scan.device_id) || super::blob_name(&scan.device_id) != name {
                return Err(OUT_OF_SEQUENCE.to_owned());
            }
            if clear.source.is_some_and(|s| !includes(scan, s)) {
                continue;
            }
            sources.extend(
                ContextSource::ALL
                    .into_iter()
                    .filter(|&s| clear.source.is_none_or(|only| only == s) && includes(scan, s)),
            );
            names.push(name.to_owned());
        }
        Ok(names)
    }

    /// Under the section lock, allow only a leftover of the sole receipt
    /// that analysis independently verifies against the committed slot.
    /// Never finish, delete or use a staged upload as evidence here.
    pub(super) fn check_staged_uploads(
        &self,
        person: &[u8; 32],
        workspace: &str,
        state: &DeviceContextStore,
    ) -> Result<(), AnalysisHold> {
        use AnalysisHold::{Incomplete, Unavailable};
        let entries = match std::fs::read_dir(self.uploads_dir(person)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(Unavailable),
        };
        for entry in entries {
            let entry = entry.map_err(|_| Unavailable)?;
            if entry.path().extension().is_none_or(|s| s != "enc") {
                continue;
            }
            let (id, receipt) = state.receipts.iter().next().ok_or(Incomplete)?;
            let name = super::blob_name(id);
            if state.receipts.len() != 1
                || entry.file_name() != std::ffi::OsStr::new(&format!("{name}.enc"))
                || !entry.file_type().map_err(|_| Unavailable)?.is_file()
            {
                return Err(Incomplete);
            }
            let upload = self
                .read_upload(person, &name)
                .map_err(|_| Incomplete)?
                .ok_or(Incomplete)?;
            if !upload
                .committed_prefix(workspace, receipt)
                .map_err(|_| Incomplete)?
            {
                return Err(Incomplete);
            }
        }
        Ok(())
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

    fn begin_upload(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        signer: Option<[u8; 32]>,
        base: Option<String>,
        args: SyncDeviceContext,
    ) -> Upload {
        let whole = is_whole_scan(&args);
        let full = whole
            || (args.transfer.is_some()
                && args.clear_disabled
                && args.base_hash.is_none()
                && args.platform == "macos");
        let selection = signer
            .zip(workspace)
            .filter(|_| full)
            .map(|(key, scope)| self.scan_selection(person, scope, key));
        Upload {
            selection,
            sender: signer.filter(|_| selection.is_none()),
            workspace: workspace.map(str::to_owned),
            base,
            receipt: Receipt {
                scan_revision: args.scan_revision.clone(),
                id: args
                    .transfer
                    .as_ref()
                    .map_or_else(String::new, |part| part.id.clone()),
                batches: Vec::new(),
                whole,
            },
            first: args,
        }
    }

    /// Return a complete update, or leave the current snapshot alone on a
    /// non-final batch or a retry. The caller holds the person's section lock.
    pub(super) fn receive_context(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        current: &DeviceContextStore,
        args: SyncDeviceContext,
        observation: Option<&Observation>,
        signer: Option<[u8; 32]>,
    ) -> Result<Option<Completed>, String> {
        let name = super::blob_name(&args.device_id);
        let partial = args.content_hash.trim() == PARTIAL_UPLOAD_HASH;
        let tagged = args.transfer.as_ref();
        if args.base_hash.is_some() && args.clear_disabled {
            return Err("A context delta cannot clear disabled sources.".to_owned());
        }
        let whole = is_whole_scan(&args);
        let hash = if whole || tagged.is_some() || args.base_hash.is_some() {
            digest(workspace, &args)?
        } else {
            String::new()
        };
        // A successful commit normally changes the base. Recognize its exact
        // receipt before comparing the client's prior revision to the new one.
        if already_committed(current, &args, partial, &hash)? {
            return Ok(None);
        }
        let writer = workspace
            .zip(signer)
            .map(|(scope, key)| Writer::new(scope, &key));
        let base = delta_base(current, &args)?;
        let observed = observation.map(|o| o.revision.as_str());
        check_scan(current, &args, observed, writer)?;
        let mut upload = self.read_upload(person, &name)?;
        check_sender(current, upload.as_ref(), &args.device_id, workspace, signer)?;
        if let Some(part) = tagged {
            if let Some(staged) = &upload
                && staged.receipt.id == part.id
            {
                let index = part.index as usize;
                if staged.receipt.replay(index, &hash)? {
                    return Ok(None);
                }
                if index != staged.receipt.batches.len() || !staged.same_transfer(workspace, &args)
                {
                    return Err(OUT_OF_SEQUENCE.to_owned());
                }
                if !staged.matches_base(current, base.as_deref(), observation) {
                    return Err(STALE_BASE.to_owned());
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
            if u.first.scan_revision != args.scan_revision {
                return Err(OUT_OF_SEQUENCE.to_owned());
            }
            check_scan(current, &u.first, observed, u.writer())?;
            merge_sections(&mut u.first.sections, &args.sections, &[], false);
            u.first.content_hash = args.content_hash;
            u
        } else {
            let mut first = self.begin_upload(person, workspace, signer, base, args);
            if let Some(bound) = first.overlap_base(current, first.base.as_deref(), observation) {
                first.base = Some(bound);
            }
            first
        };
        if update.receipt.batches.len() >= MAX_TRANSFER_BATCHES as usize {
            return Err(OUT_OF_SEQUENCE.to_owned());
        }
        update.receipt.batches.push(hash);
        if partial {
            self.stage_upload(person, &name, &update)?;
            if update.receipt.batches.len() == 1
                && let Some(selection) = update.selection
            {
                self.consume_selection(person, workspace, selection);
            }
            return Ok(None);
        }
        let writer = update.writer();
        let receipt = (update.receipt.whole
            || update.first.transfer.is_some()
            || update.first.base_hash.is_some())
        .then_some(update.receipt);
        Ok(Some(Completed {
            writer,
            args: update.first,
            receipt,
            selection: update.selection,
        }))
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_empty_section_alone_does_not_carry_a_hold() {
        let old: DeviceContextSections =
            serde_json::from_value(json!({"contacts":[],"notes":[{"title":"First"}]})).unwrap();
        let other: DeviceContextSections =
            serde_json::from_value(json!({"contacts":[],"notes":[{"title":"Second"}]})).unwrap();
        assert!(!retains_section(&old, &other));
        assert!(retains_section(&old, &old));
        let combined =
            serde_json::from_value(json!({"notes":[{"title":"Second"},{"title":"First"}]}))
                .unwrap();
        assert!(retains_section(&old, &combined));
    }

    #[test]
    fn a_full_scan_needs_every_part_in_the_same_workspace() {
        let note = json!({"title":"Reading room shelf labels","folder":"Library / East","modifiedIso":"","excerpt":"Read / label"});
        let sections: DeviceContextSections =
            serde_json::from_value(json!({"contacts":[],"reminders":[],"notes":[note]})).unwrap();
        // Independently encoded sorted Apple JSON followed by the source names.
        let hash = "43d5a40edd8d2aabbb759e0c86c7ba5c12f2e8bd7ccaaf1158deb0859929bba2";
        let device = serde_json::from_value(json!({
            "deviceId":"notebook","deviceName":"Notebook","platform":"macos","osVersion":"",
            "updatedAtMs":0,"contentHash":"","distilledHash":"","distilledAtMs":0,
            "distilledFactsCount":0,"distillationPending":true,"itemCounts":{},"lifeSummary":"",
            "enabledSources":["contacts","notes","reminders"],"presentSources":["notes"]
        }))
        .unwrap();
        for groups in [
            vec![
                json!({"contacts":[],"reminders":[]}),
                json!({"notes":[note]}),
            ],
            vec![
                json!({"contacts":[]}),
                json!({"reminders":[]}),
                json!({"notes":[note]}),
            ],
        ] {
            let mut receipt = Receipt {
                id: "upload".into(),
                whole: false,
                scan_revision: (groups.len() == 3).then(|| "d".repeat(64)),
                batches: Vec::new(),
            };
            for (index, group) in groups.iter().enumerate() {
                let mut part: SyncDeviceContext = serde_json::from_value(json!({
                    "deviceId":"notebook","deviceName":"Notebook","platform":"macos","osVersion":"",
                    "enabledSources":["contacts","notes","reminders"],"sections":group,"clearDisabled":index==0,
                    "transfer":{"id":"upload","count":groups.len(),"index":index},
                    "contentHash":if index+1==groups.len(){hash}else{PARTIAL_UPLOAD_HASH}
                })).unwrap();
                part.scan_revision.clone_from(&receipt.scan_revision);
                receipt.batches.push(digest(Some("home"), &part).unwrap());
            }
            let encoded = serde_json::to_value(&receipt).unwrap();
            assert_eq!(encoded.get("scan_revision").is_some(), groups.len() == 3);
            let mut receipt: Receipt = serde_json::from_value(encoded).unwrap();
            let matches = |scope, sections| {
                receipt
                    .proves_full_transfer(scope, &device, || Ok(sections))
                    .unwrap()
            };
            assert!(matches("home", sections.clone()));
            assert!(!matches("away", sections.clone()));
            let mut changed = sections.clone();
            changed.notes.as_mut().unwrap()[0].excerpt.push('!');
            assert!(!matches("home", changed));
            let mut omitted = sections.clone();
            omitted.reminders = None;
            assert!(!matches("home", omitted));
            receipt.scan_revision = Some("e".repeat(64));
            assert!(
                !receipt
                    .proves_full_transfer("home", &device, || Ok(sections.clone()))
                    .unwrap()
            );
        }
    }

    #[test]
    fn direct_note_origin_is_bound_to_the_sender_and_every_signed_batch() {
        let wire = json!({"notes":[{"excerpt":"Proof sheets are stored in the violet drawer.","folder":"Studio","modifiedIso":"2026-01-05T12:00:00Z","origin":"appleNotes","title":"Workshop"}],"reminders":[{"completed":false,"dueIso":"","list":"Studio","notesExcerpt":"","priority":0,"title":"Trim sheets"}]});
        let device = serde_json::from_value(json!({
            "deviceId":"notebook","deviceName":"Notebook","platform":"macos","osVersion":"",
            "updatedAtMs":0,"contentHash":"","distilledHash":"","distilledAtMs":0,
            "distilledFactsCount":0,"distillationPending":true,"itemCounts":{},"lifeSummary":"",
            "enabledSources":["notes","reminders"],"presentSources":["reminders","notes"]
        }))
        .unwrap();
        let direct: DeviceContextSections = serde_json::from_value(wire.clone()).unwrap();
        let mut legacy = wire.clone();
        legacy["notes"][0].as_object_mut().unwrap().remove("origin");
        let mixed: DeviceContextSections = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&mixed).unwrap()["notes"],
            legacy["notes"]
        );
        let notes = |s: &DeviceContextSections| DeviceContextSections {
            notes: s.notes.clone(),
            ..Default::default()
        };
        assert!(retains_section(&notes(&mixed), &notes(&direct)));
        let mut unknown = wire.clone();
        unknown["notes"][0]["origin"] = json!("transcript");
        assert!(serde_json::from_value::<DeviceContextSections>(unknown).is_err());
        // Sorted Apple JSON + "notes,reminders". The actual transfer order
        // is the collector's declaration order, not alphabetical order.
        for (fields, hash, expected, other) in [
            (
                &wire,
                "3d3f7cb65f8dd77f9d8ed1866cbaddfe3fb69a2ac82c72393fb9b64ed0569e87",
                &direct,
                &mixed,
            ),
            (
                &legacy,
                "768f1d28b5c99682a7ee588dc0e8a51817efa04c4d148f94f871899a52c4f14f",
                &mixed,
                &direct,
            ),
        ] {
            let mut receipt = Receipt {
                id: "upload".into(),
                whole: false,
                scan_revision: None,
                batches: Vec::new(),
            };
            for (index, group) in [
                json!({"reminders":fields["reminders"]}),
                json!({"notes":fields["notes"]}),
            ]
            .iter()
            .enumerate()
            {
                let part:SyncDeviceContext=serde_json::from_value(json!({
                    "deviceId":"notebook","deviceName":"Notebook","platform":"macos","osVersion":"",
                    "enabledSources":["notes","reminders"],"sections":group,"clearDisabled":index==0,
                    "transfer":{"id":"upload","count":2,"index":index},
                    "contentHash":if index==1{hash}else{PARTIAL_UPLOAD_HASH}
                })).unwrap();
                receipt.batches.push(digest(Some("home"), &part).unwrap());
            }
            assert!(
                receipt
                    .proves_full_transfer("home", &device, || Ok(expected.clone()))
                    .unwrap()
            );
            assert!(
                !receipt
                    .proves_full_transfer("home", &device, || Ok(other.clone()))
                    .unwrap()
            );
        }
    }
}
