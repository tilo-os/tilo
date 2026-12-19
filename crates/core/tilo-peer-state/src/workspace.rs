//! Workspace-policy leaves shared by the shell and certified browser peer.
mod admit;
mod adopt;
pub mod base;
pub mod basis;
pub mod compaction;
pub mod membership;
pub(crate) mod policy;
pub(crate) mod read;
pub mod rows;
pub mod saved_shortcut;
pub mod share;
pub(crate) mod signature;
pub use admit::{
    AdmissionFailure, AdmittedWorkspace, SenderAccess, WorkspaceAdmission, WorkspaceRefusal,
    Writer, admit_workspace_changes,
};
pub use adopt::adopt_workspace;
use automerge::{AutoCommit, ROOT, ReadDoc, ScalarValue, Value};
pub use rows::{GovernanceRow, changed_rows, changed_rows_by, governance_rows};
pub use saved_shortcut::{
    Saver, proven, proven_saver, sign_saved_shortcut, sign_saved_shortcut_as_agent,
    sign_saved_shortcut_async, workspace_revocations,
};
use std::collections::BTreeMap;
use tilo_automerge::ReadTyped as _;
/// Every value the workspace's governance records, exactly as stored.
///
/// Member, grant and identity rows are the raw blobs the document holds, not their
/// decoded form: equality is the byte-exact comparison
/// [`governance_unchanged`] needs, so a device that may not write governance cannot
/// slip a changed but undecodable (or re-encoded) row past it. Decoded views of the
/// same document state live on its cache (`crate::cached_document::CachedDocument::policy`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceGovernance {
    /// The structural owner's person key (`owner`).
    pub owner: Option<String>,
    /// `sandbox.*`: JSON sandbox `CapOverride` blobs keyed by id.
    pub sandbox: BTreeMap<String, Vec<u8>>,
    /// `peers.*`: self-asserted display names keyed by device key, or by a
    /// person's user root for someone the workspace holds by root alone.
    pub peers: BTreeMap<String, String>,
    /// `peer_identities_v1.*`: postcard `DeviceRow` rows keyed by device key.
    pub identities: BTreeMap<String, Vec<u8>>,
    /// The workspace's checkpoint coverage bytes.
    pub coverage: Option<Vec<u8>>,
    /// `invitation_receipts_v1.*`: every redemption receipt, keyed by invite id.
    pub invitation_receipts: BTreeMap<String, Vec<Vec<u8>>>,
    /// `invitation_parts_v1.*`: the runs of signed invitations receipts
    /// share, keyed by their digest ([`crate::state::invitation_receipts`]).
    pub invitation_parts: BTreeMap<String, Vec<Vec<u8>>>,
}
impl WorkspaceGovernance {
    fn absent() -> Self {
        Self {
            owner: None,
            sandbox: BTreeMap::new(),
            peers: BTreeMap::new(),
            identities: BTreeMap::new(),
            coverage: None,
            invitation_receipts: BTreeMap::new(),
            invitation_parts: BTreeMap::new(),
        }
    }
}
/// The workspace's authority: its membership as the operations its document
/// holds make it ([`crate::members::replay`]).
#[must_use]
pub fn policy_of(doc: &AutoCommit, workspace: &str) -> tilo_action_policy::WorkspacePolicy {
    crate::members::replay(doc, workspace)
}
pub fn governance_of(doc: Option<&AutoCommit>) -> WorkspaceGovernance {
    let Some(doc) = doc else {
        return WorkspaceGovernance::absent();
    };
    let mut governance = WorkspaceGovernance::absent();
    let result = read::visit_governance_entries(doc, |entry| {
        match entry {
            read::GovernanceEntry::Owner(value) => governance.owner = Some(value.to_owned()),
            read::GovernanceEntry::Sandbox { key, bytes } => {
                governance.sandbox.insert(key.to_owned(), bytes.to_vec());
            }
            read::GovernanceEntry::Peer { key, name } => {
                governance.peers.insert(key.to_owned(), name.to_owned());
            }
            read::GovernanceEntry::Identity { key, bytes } => {
                governance.identities.insert(key.to_owned(), bytes.to_vec());
            }
        }
        Ok::<(), std::convert::Infallible>(())
    });
    // The visitor is infallible.
    debug_assert!(result.is_ok());
    governance.coverage = crate::coverage::coverage_bytes(doc);
    governance.invitation_receipts = invitation_receipts(doc).unwrap_or_default();
    governance.invitation_parts = crate::state::invitation_receipts::parts(doc).unwrap_or_default();
    governance
}

/// The certificate and revocations one [`WorkspaceGovernance::identities`] row
/// carries, for a reader outside admission that judges the identity history
/// (a server's historical retention proof) without the rest of the row.
#[derive(Clone, Debug)]
pub struct IdentityRow {
    /// The device certificate the row names.
    pub device_cert: tilo_user_identity::DeviceCert,
    pub revocations: Vec<tilo_user_identity::RevocationEntry>,
    /// The row is kept for the history that names it, and the device is not one of the
    /// workspace's devices any more
    /// ([`PeerGovernance::removed_from_member_list`](crate::PeerGovernance::removed_from_member_list)).
    pub removed: bool,
}

/// Decode one [`WorkspaceGovernance::identities`] row exactly as admission does.
pub fn identity_row(bytes: &[u8]) -> Result<IdentityRow, String> {
    let identity = crate::state::DeviceRow::decode(bytes).map_err(|error| error.to_string())?;
    Ok(IdentityRow {
        device_cert: identity.device_cert,
        revocations: identity.revocations,
        removed: identity.removed,
    })
}

/// The receipt log the workspace is founded with, when it holds one.
fn receipt_log(doc: &AutoCommit) -> Result<Option<automerge::ObjId>, String> {
    match doc
        .get(ROOT, crate::state::invitation_receipts::RECEIPTS_KEY)
        .map_err(|error| error.to_string())?
    {
        Some((Value::Object(automerge::ObjType::Map), log)) => Ok(Some(log)),
        Some(_) => Err("the governance's invitation receipt log is not a map".to_string()),
        None => Ok(None),
    }
}

/// The redemption receipts `doc` records, by invite id: every receipt it has
/// seen under one invitation, as the log holds them.
/// The receipts kept under `key`, one invitation's id: [`invitation_receipts`]
/// of one invitation, without reading anyone else's.
pub(crate) fn invitation_receipts_of(doc: &AutoCommit, key: &str) -> Result<Vec<Vec<u8>>, String> {
    let Some(log) = receipt_log(doc)? else {
        return Ok(Vec::new());
    };
    let mut receipts = Vec::new();
    for (value, _) in doc.get_all(&log, key).map_err(|error| error.to_string())? {
        match value {
            Value::Scalar(value) => match value.as_ref() {
                ScalarValue::Bytes(bytes) => receipts.push(bytes.clone()),
                _ => return Err("the governance's invitation receipt is not bytes".to_string()),
            },
            Value::Object(_) => {
                return Err("the governance's invitation receipt is not bytes".to_string());
            }
        }
    }
    Ok(receipts)
}
pub(crate) fn invitation_receipts(
    doc: &AutoCommit,
) -> Result<BTreeMap<String, Vec<Vec<u8>>>, String> {
    let Some(log) = receipt_log(doc)? else {
        return Ok(BTreeMap::new());
    };
    let mut receipts: BTreeMap<String, Vec<Vec<u8>>> = BTreeMap::new();
    for key in doc.keys(&log) {
        let values = doc
            .get_all(&log, &key)
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|(value, _)| match value {
                Value::Scalar(value) => match value.as_ref() {
                    ScalarValue::Bytes(bytes) => Ok(bytes.clone()),
                    _ => Err("the governance's invitation receipt is not bytes".to_string()),
                },
                Value::Object(_) => {
                    Err("the governance's invitation receipt is not bytes".to_string())
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        receipts.entry(key).or_default().extend(values);
    }
    Ok(receipts)
}

/// Whether every redemption `before` records is still in `after`, byte for
/// byte, under the invitation it redeemed, and every invitation part it
/// keeps is still kept: a receipt is checked on the invitation its parts
/// put back together.
///
/// An invitation admits one person: whoever redeems it writes its receipt, and
/// that receipt is the workspace's record from then on. A batch may redeem an
/// invitation the workspace holds no redemption of, and nothing else.
///
/// A log this build cannot read is not evidence of either: it keeps nothing.
pub(crate) fn redemptions_kept(before: Option<&AutoCommit>, after: &AutoCommit) -> bool {
    use crate::state::invitation_receipts::parts;
    let Some(before) = before else {
        return true;
    };
    let (Ok(held_parts), Ok(written_parts)) = (parts(before), parts(after)) else {
        return false;
    };
    let parts_kept = held_parts.iter().all(|(key, held)| {
        written_parts
            .get(key)
            .is_some_and(|written| held.iter().all(|value| written.contains(value)))
    });
    let (Ok(before), Ok(after)) = (invitation_receipts(before), invitation_receipts(after)) else {
        return false;
    };
    // An invitation the workspace redeemed keeps exactly its receipts; one it
    // never redeemed may be redeemed now.
    parts_kept
        && before.iter().all(|(invite, held)| {
            after.get(invite).is_some_and(|written| {
                held.iter().all(|value| written.contains(value))
                    && written.iter().all(|value| held.contains(value))
            })
        })
}

/// The workspace's name and authority as `candidate` records them, for the workspace
/// it declares. Rows that do not decode are skipped.
pub fn extract_listed_fields(
    candidate: &AutoCommit,
) -> (Option<String>, tilo_action_policy::WorkspacePolicy) {
    let text = |key: &str| candidate.str_at(&ROOT, key);
    let workspace = text("workspace").unwrap_or_default();
    (
        text("name"),
        crate::workspace::policy_of(candidate, &workspace),
    )
}
/// Parse the complete batch and apply to a disposable candidate, never the owner.
/// Changes with absent dependencies remain queued, as with `apply_changes`.
/// A workspace document's change as the workspace sends it: compressed, once it
/// is large enough to gain from it. Governance holds certificates and receipts
/// as JSON text, which compresses several times over, and a workspace's base
/// carries all of it in one change: sent raw, a newcomer to a workspace of
/// hundreds downloaded megabytes before it saw anything. Every reader takes a
/// compressed change as it takes a raw one, and its hash is the raw change's.
#[must_use]
pub fn sent_change(mut change: automerge::Change) -> Vec<u8> {
    change.bytes().into_owned()
}

pub fn candidate(
    before: Option<&AutoCommit>,
    changes: &[Vec<u8>],
) -> Result<AutoCommit, AdmissionFailure> {
    candidate_on(before.cloned().unwrap_or_else(AutoCommit::new), changes)
}

/// [`candidate`] built on `candidate`, taken rather than copied.
///
/// # Errors
/// As [`candidate`].
pub fn candidate_on(
    mut candidate: AutoCommit,
    changes: &[Vec<u8>],
) -> Result<AutoCommit, AdmissionFailure> {
    // Each entry is one complete change chunk; their concatenation is ordinary
    // storage, admitted like any other untrusted document mutation. A change under a number its
    // writer gave another is a writer that signed twice under one number, which no copy can
    // decide: every generation of a workspace's history gives each writer its own actor, so the
    // batch is refused as it came rather than half taken in.
    let storage = changes.concat();
    candidate.reset_diff_cursor();
    apply_storage(&mut candidate, &storage)?;
    Ok(candidate)
}

/// The changes `applied` newly made to `candidate` are the devices' that signed them, whichever
/// device relayed them to us.
///
/// A change's actor is chosen by whoever writes it: a member could put another device's actor on
/// a change and have every rebase read it as that device's own. Each change carries its device's
/// signature, and its actor must be that device's of the generation it was written in
/// ([`signature`]). A device's host actor is its own only where `judged` lists it among the
/// workspace's hosts ([`crate::state::keeping_devices_of`]). The operations of one change sign
/// the writes before them and nothing after. The generation moves only with a base: no other
/// change writes what a base says of itself.
///
/// The changes among `signed_here` are this device's own, signed a moment ago
/// ([`WorkspaceAdmission::signed_here`]).
///
/// Each change also says whether its past is what `before` holds and nothing that moves anyone's
/// standing besides ([`SignedChange::held_past`]): only then is its signer judged as `before`
/// holds the workspace, and otherwise as its own past held it.
fn signed_actors(
    judged: &AutoCommit,
    candidate: &AutoCommit,
    applied: Vec<automerge::Change>,
    workspace: &str,
    (before, signed_here): (Option<&AutoCommit>, &[automerge::ChangeHash]),
) -> Result<std::collections::BTreeMap<[u8; 32], Vec<SignedChange>>, AdmissionFailure> {
    let generation = base::generation(candidate);
    // The devices whose host actor a change may carry: those `judged` names as keeping the
    // workspace, and, while it names none, the device it was founded on, which writes it before
    // any address is recorded.
    let mut hosts: Vec<[u8; 32]> = crate::state::keeping_devices_of(judged)
        .into_iter()
        .map(|hint| hint.host.device_public_key)
        .collect();
    if hosts.is_empty() {
        hosts.extend(founder_of(judged));
    }
    let held: std::collections::BTreeSet<automerge::ChangeHash> = before
        .map(AutoCommit::committed_heads)
        .unwrap_or_default()
        .into_iter()
        .collect();
    // Each applied change's past as far as the batch shows it: the heads of `before` it stands
    // on, and whether a change of the batch in it moves anyone's standing.
    let mut pasts: BTreeMap<automerge::ChangeHash, (std::collections::BTreeSet<_>, bool)> =
        BTreeMap::new();
    let mut signed: std::collections::BTreeMap<[u8; 32], Vec<SignedChange>> =
        std::collections::BTreeMap::new();
    // Where the objects the batch's operations name lie, placed once for every change.
    let mut places = rows::Places::default();
    for change in applied {
        // One decode of the change's operations, read by what the change writes and by the
        // operations it carries.
        let operations = change.decode().operations;
        // What a base says of itself is the base's alone: a change that writes it otherwise
        // would move the generation every other change is read at.
        if !change.deps().is_empty() && writes_base_key(&operations) {
            return Err(WorkspaceRefusal::GovernanceWriter.into());
        }
        // Every change is its device's, whichever device relayed it: the signature names the
        // writer, and the actor must be that device's of this generation.
        let signed_by = signature::verify(&change, generation, &hosts, signed_here)?;
        // A device the history names a host writes under its host actor from then on, as the
        // copies holding that history took its changes in: one a later change took off the list
        // still wrote its earlier changes as the host it was.
        hosts.extend(hosts_named(&operations));
        let (covered, moved) = change_past(change.deps(), &pasts, &held);
        let held_past = before.is_some() && !moved && covered.len() == held.len();
        // A base's own change holds the history's operations as its state, not as writes of
        // its own: the compaction's signature holds the base, and [`super::compaction`] judges
        // its maker. It is skipped by [`signers_permitted`] too.
        if generation > 0 && change.deps().is_empty() {
            pasts.insert(change.hash(), (covered, true));
            signed.entry(signed_by).or_default().push(SignedChange {
                change,
                written: rows::Written::default(),
                author: None,
                held_past: false,
            });
            continue;
        }
        let author = verify_change_ops(&operations, signed_by, workspace)?;
        // Where the change's writes lie, read once against the document that holds them.
        let written = rows::written_ops(candidate, &mut places, &operations).ok_or_else(|| {
            WorkspaceRefusal::Malformed("a change writes an object no key holds".into())
        })?;
        let shifts_standing = written.keys().keys().any(|key| {
            STANDING_KEYS.contains(&key.as_str()) || crate::members::op::keyed(key).is_some()
        });
        pasts.insert(change.hash(), (covered, moved || shifts_standing));
        signed.entry(signed_by).or_default().push(SignedChange {
            change,
            written,
            author,
            held_past,
        });
    }
    Ok(signed)
}

fn writes_base_key(operations: &[automerge::legacy::Op]) -> bool {
    operations.iter().any(|op| {
        matches!(
            (&op.obj, &op.key),
            (automerge::legacy::ObjectId::Root, automerge::legacy::Key::Map(key))
                if base::written_by_base(key)
        )
    })
}

fn change_past(
    deps: &[automerge::ChangeHash],
    pasts: &BTreeMap<
        automerge::ChangeHash,
        (std::collections::BTreeSet<automerge::ChangeHash>, bool),
    >,
    held: &std::collections::BTreeSet<automerge::ChangeHash>,
) -> (std::collections::BTreeSet<automerge::ChangeHash>, bool) {
    let mut covered = std::collections::BTreeSet::new();
    let mut moved = false;
    for dep in deps {
        if let Some((heads, moves)) = pasts.get(dep) {
            covered.extend(heads.iter().copied());
            moved |= *moves;
        } else if held.contains(dep) {
            covered.insert(*dep);
        }
    }
    (covered, moved)
}

fn verify_change_ops(
    operations: &[automerge::legacy::Op],
    signed_by: [u8; 32],
    workspace: &str,
) -> Result<Option<tilo_user_identity::DeviceCert>, AdmissionFailure> {
    // A change that carries no operation signs nothing for one: its writes are not digested.
    let writes = crate::members::op::carries_ops(operations)
        .then(|| crate::members::op::writes_of_ops(operations))
        .transpose()
        .map_err(|error| crate::members::op::logged(error, crate::members::op::kept(operations)))
        .map_err(|error| AdmissionFailure::Refused(WorkspaceRefusal::Malformed(error)))?;
    let author = writes
        .as_ref()
        .and_then(|writes| writes.ops.first())
        .map(|(op, _)| op.author.clone());
    if let Some(writes) = writes.filter(|_| author.is_some()) {
        // The operations sign the writes before them in their own change, and nothing after:
        // one digest, no trailing write.
        if writes.trailing
            || writes
                .ops
                .iter()
                .any(|(op, before)| op.writes != Some(*before))
        {
            return Err(WorkspaceRefusal::Unsigned.into());
        }
        // And they are the change signer's own: a change is its writer's, and another
        // device's operation in it is the writer vouching for what it did not sign.
        if writes
            .ops
            .iter()
            .any(|(op, _)| op.author.device_public_key != signed_by)
        {
            return Err(WorkspaceRefusal::ForeignActor.into());
        }
        for (op, _) in &writes.ops {
            op.verify(workspace)
                .map_err(|_| WorkspaceRefusal::Unsigned)?;
        }
    }
    Ok(author)
}

/// The document keys whose writes move a device's standing: its row, its key's grant, and the
/// devices keeping the workspace. Membership operations move it too.
const STANDING_KEYS: [&str; 3] = [
    "peer_identities_v1",
    collab_types::workspace_grant::WORKSPACE_GRANTS_KEY,
    crate::state::WORKSPACE_KEEPING_DEVICES_KEY,
];

/// One change, decoded once: the change itself, where its writes lie, and whether it carries a
/// membership operation.
pub(crate) struct SignedChange {
    change: automerge::Change,
    written: rows::Written,
    /// The certificate of the first operation the change carries, when it carries one.
    author: Option<tilo_user_identity::DeviceCert>,
    /// Whether the change's past is everything `before` holds, and what the batch adds to it
    /// moves no one's standing: its signer is judged as `before` holds the workspace.
    held_past: bool,
}

/// The devices whose own signed address `operations` put among the workspace's hosts
/// ([`crate::state::keeping_devices_of`] reads the same entries).
fn hosts_named(operations: &[automerge::legacy::Op]) -> Vec<[u8; 32]> {
    operations
        .iter()
        .filter_map(|op| {
            let (
                automerge::legacy::Key::Map(key),
                automerge::legacy::OpType::Put(ScalarValue::Str(json)),
            ) = (&op.key, &op.action)
            else {
                return None;
            };
            let hint: crate::join::TransportHint = tilo_failure::ignored!(
                "a value that is no host's address names no host",
                serde_json::from_str(json.as_str()).ok()
            )?;
            (hex::encode(hint.host.device_public_key) == key.as_str()
                && tilo_workspace_join::verify_transport_hint(&hint).is_ok())
            .then_some(hint.host.device_public_key)
        })
        .collect()
}

/// The device the workspace was founded on, as `doc`'s governance names it.
fn founder_of(doc: &AutoCommit) -> Option<[u8; 32]> {
    let (Value::Scalar(value), _) = doc.get(ROOT, crate::state::seed::FOUNDER).ok().flatten()?
    else {
        return None;
    };
    let ScalarValue::Str(founder) = value.as_ref() else {
        return None;
    };
    <[u8; 32]>::try_from(hex::decode(founder).ok()?).ok()
}

/// Apply `storage` to `candidate`, keeping changes whose dependencies are not there yet.
fn apply_storage(candidate: &mut AutoCommit, storage: &[u8]) -> Result<(), AdmissionFailure> {
    if storage.is_empty() {
        return Ok(());
    }
    tilo_automerge_isolate::apply(
        candidate,
        storage,
        tilo_automerge_isolate::Dependencies::RetainOrphans,
    )
    .map(drop)
    .map_err(|error| match crate::AdmissionError::from(error) {
        crate::AdmissionError::Rejected { detail, .. } => {
            AdmissionFailure::Refused(WorkspaceRefusal::Malformed(detail))
        }
        crate::AdmissionError::Device(reason) => AdmissionFailure::Device(reason),
        other => AdmissionFailure::Refused(WorkspaceRefusal::Malformed(other.to_string())),
    })
}

pub fn declared_workspace_mismatches(candidate: &AutoCommit, workspace: uuid::Uuid) -> bool {
    let declared = match candidate.get(ROOT, "workspace").ok().flatten() {
        Some((Value::Scalar(s), _)) => match s.as_ref() {
            ScalarValue::Str(value) => tilo_failure::ignored!(
                "a workspace id that does not parse declares no other workspace",
                uuid::Uuid::parse_str(value).ok()
            ),
            _ => None,
        },
        _ => None,
    };
    declared.is_some_and(|declared| declared != workspace)
}
/// Whether `after` carries the governance `before` does, compared by value: a
/// peer echoing governance it learned re-states it under its own actor, which
/// is not a change. Durable receipts and import proposals are in the governance too.
pub fn governance_unchanged(before: Option<&AutoCommit>, after: &AutoCommit) -> bool {
    changed_rows(before, Some(after), true).is_empty()
}

/// What `value` holds, as stored: bytes as bytes, and any value of another
/// shape as what it prints, so a writer's value of an unexpected shape is a
/// value too.
fn held_bytes(value: &Value<'_>) -> Vec<u8> {
    match value {
        Value::Scalar(value) => match value.as_ref() {
            ScalarValue::Bytes(bytes) => bytes.clone(),
            other => format!("{other:?}").into_bytes(),
        },
        Value::Object(kind) => format!("{kind:?}").into_bytes(),
    }
}

/// The workspace's settings as stored: its name, its saved grant sets and its
/// entry.
/// Whatever a key holds counts, so a value of another shape than a writer
/// writes is a change too.
fn settings_of(doc: Option<&AutoCommit>) -> Vec<(String, Vec<u8>)> {
    use tilo_desktop_model::projection::{
        WORKSPACE_CONTENT_KEY, WORKSPACE_ENTRY_KEY, WORKSPACE_NAME_KEY, WORKSPACE_PRESETS_KEY,
    };
    let Some(doc) = doc else {
        return Vec::new();
    };
    let mut settings = Vec::new();
    for key in [
        WORKSPACE_NAME_KEY,
        WORKSPACE_PRESETS_KEY,
        WORKSPACE_ENTRY_KEY,
        WORKSPACE_CONTENT_KEY,
    ] {
        let Some((value, obj)) = doc.get(ROOT, key).ok().flatten() else {
            continue;
        };
        settings.push((key.to_owned(), held_bytes(&value)));
        if matches!(value, Value::Object(_)) {
            for entry in doc.keys(&obj) {
                if let Some((value, _)) = doc.get(&obj, &entry).ok().flatten() {
                    settings.push((format!("{key}/{entry}"), held_bytes(&value)));
                }
            }
        }
    }
    settings
}
/// The key holding effect receipts: `{<person>/<invocation> → JSON receipt}}`.
const EFFECT_RECEIPTS: &str = tilo_desktop_model::projection::WORKSPACE_EFFECT_RECEIPTS_KEY;
/// The key anchoring archived receipts: `{<person>/<device> → root}`.
const EFFECT_HISTORY: &str = tilo_desktop_model::projection::WORKSPACE_EFFECT_HISTORY_KEY;
/// The key holding write refusals: `{<person>/<device> → {route and author →
/// postcard refusal}}`.
const WRITE_REFUSALS: &str = tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY;

/// Decode one stored effect receipt. An unreadable receipt carries no evidence:
/// it is treated as absent everywhere, as it always has been.
fn decode_receipt(bytes: &[u8]) -> Option<serde_json::Value> {
    tilo_failure::ignored!(
        "an unreadable receipt carries no evidence",
        serde_json::from_slice(bytes).ok()
    )
}

/// Every row of the founded map `key`, `{<row> → bytes}`, borrowed, with no
/// decoding.
fn visit_row_bytes<E>(
    doc: &AutoCommit,
    key: &str,
    mut visit: impl FnMut(&str, &[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let Some((Value::Object(_), rows)) = doc.get(ROOT, key).ok().flatten() else {
        return Ok(());
    };
    for row in doc.keys(&rows) {
        if let Some((Value::Scalar(value), _)) = doc.get(&rows, row.as_str()).ok().flatten()
            && let ScalarValue::Bytes(bytes) = value.as_ref()
        {
            visit(&row, bytes)?;
        }
    }
    Ok(())
}

/// The invocation id a receipt's row key names.
fn receipt_invocation(row: &str) -> &str {
    row.split_once('/')
        .map_or(row, |(_, invocation)| invocation)
}

/// What `doc` holds under the founded map `key`, `{<row> → bytes}`, as stored,
/// with any value of another shape counted too: the rows a member writes.
fn row_values(doc: Option<&AutoCommit>, key: &str) -> BTreeMap<String, Vec<u8>> {
    let mut values = BTreeMap::new();
    let Some(doc) = doc else {
        return values;
    };
    let Some((Value::Object(_), rows)) = doc.get(ROOT, key).ok().flatten() else {
        return values;
    };
    for row in doc.keys(&rows) {
        if let Some((value, _)) = doc.get(&rows, row.as_str()).ok().flatten() {
            values.insert(row, held_bytes(&value));
        }
    }
    values
}

/// The person and rest of a row key `<person>/<rest>`.
fn row_parts(row: &str) -> Option<(&str, &str)> {
    row.split_once('/')
}

/// Whether every effect receipt and history anchor `after` adds or changes
/// against `before` is `person`'s own (none is when no person is known):
/// in their row, each new receipt
/// naming them or an agent acting for them as its actor, and each anchor in
/// their row. A receipt is its
/// recorder's: only that member's devices write their rows.
///
/// `changes` are the writing device's own changes: only the rows they write are read, so a batch
/// of several devices' rows is each device's own. `None` reads the key whole, as a carrier's
/// write of someone else's change is read.
#[must_use]
pub fn effect_slices_kept(
    before: Option<&AutoCommit>,
    after: &AutoCommit,
    person: Option<&[u8; 32]>,
    changes: Option<&[automerge::Change]>,
) -> bool {
    let person = person.map(hex::encode).unwrap_or_default();
    let own =
        |row: &str| !person.is_empty() && row_parts(row).is_some_and(|(slice, _)| slice == person);
    let held = row_values(before, EFFECT_RECEIPTS);
    let receipts = row_values(Some(after), EFFECT_RECEIPTS);
    let written =
        changes.and_then(|changes| rows::entries_written(after, changes, EFFECT_RECEIPTS));
    for (row, bytes) in &receipts {
        if written.as_ref().is_some_and(|rows| !rows.contains(row)) {
            continue;
        }
        if held.get(row) == Some(bytes) {
            continue;
        }
        if !own(row) {
            return false;
        }
        let Some((_, invocation)) = row_parts(row) else {
            continue;
        };
        let Ok(receipt) =
            serde_json::from_slice::<tilo_actions::receipt::WorkspaceEffectReceipt>(bytes)
        else {
            return false;
        };
        if receipt.invocation.0.to_string() != invocation
            || !(receipt.actor.person_id() == Some(person.as_str())
                || receipt.actor.agent_id().is_some()
                || receipt.actor.app().is_some())
        {
            return false;
        }
    }
    let anchors = row_values(before, EFFECT_HISTORY);
    let written = row_values(Some(after), EFFECT_HISTORY);
    let written_anchors =
        changes.and_then(|changes| rows::entries_written(after, changes, EFFECT_HISTORY));
    anchors
        .keys()
        .chain(written.keys())
        .filter(|row| anchors.get(*row) != written.get(*row))
        .filter(|row| {
            written_anchors
                .as_ref()
                .is_none_or(|rows| rows.contains(*row))
        })
        .all(|row| own(row))
}

/// Whether every effect receipt or history anchor the patches change is `person`'s own: in their
/// row, each new receipt naming them or an agent acting for them, and each anchor in their row.
/// `receipts` and `anchors` are the rows the writing device's own changes name; `None` reads the
/// key whole, as a carrier's write of another's change is read. A receipt taken away is not
/// evidence added; one written over another's row, or to a shape no receipt reads as, is.
fn effect_slices_in(
    patches: &[automerge::Patch],
    after: &AutoCommit,
    before: Option<&AutoCommit>,
    person: Option<&[u8; 32]>,
    receipts: Option<&std::collections::BTreeSet<String>>,
    anchors: Option<&std::collections::BTreeSet<String>>,
) -> bool {
    use automerge::patches::PatchAction;
    use automerge::{Prop, Value as Plain};
    let who = person.map(hex::encode).unwrap_or_default();
    let own = |row: &str| !who.is_empty() && row_parts(row).is_some_and(|(slice, _)| slice == who);
    for patch in patches {
        let mut keys: Vec<String> = Vec::new();
        let mut nested = true;
        for (_, prop) in &patch.path {
            match prop {
                Prop::Map(key) => keys.push(key.clone()),
                Prop::Seq(_) => {
                    nested = false;
                    break;
                }
            }
        }
        let value = match &patch.action {
            PatchAction::PutMap { key, value, .. } => {
                keys.push(key.clone());
                Some(&value.0)
            }
            PatchAction::DeleteMap { key } => {
                keys.push(key.clone());
                None
            }
            PatchAction::Conflict { prop } | PatchAction::Increment { prop, .. } => match prop {
                Prop::Map(key) => {
                    keys.push(key.clone());
                    None
                }
                Prop::Seq(_) => {
                    nested = false;
                    None
                }
            },
            _ => {
                nested = false;
                None
            }
        };
        let Some(key) = keys.first() else { continue };
        let receipts_key = key == EFFECT_RECEIPTS;
        if !receipts_key && key != EFFECT_HISTORY {
            continue;
        }
        if !nested {
            return false;
        }
        if keys.len() == 1 {
            // The map under the key. A receipt map made or taken away writes no row, and one made
            // where none was held writes none either; anything else is read whole, as the row
            // scans below cannot name its rows.
            match value {
                Some(Plain::Object(_)) if !holds_key(before, key) => continue,
                None if receipts_key => continue,
                _ => {
                    return effect_slices_kept(before, after, person, None);
                }
            }
        }
        let row = keys.get(1).map_or("", String::as_str);
        let named = if receipts_key { receipts } else { anchors };
        if named.is_some_and(|rows| !rows.contains(row)) {
            continue;
        }
        let held = row_held(before, key, row);
        let changed = row_held(Some(after), key, row);
        if held == changed {
            continue;
        }
        if receipts_key {
            let Some(bytes) = changed else {
                // A receipt taken away is not evidence added.
                continue;
            };
            if !own(row) {
                return false;
            }
            let Some((_, invocation)) = row_parts(row) else {
                continue;
            };
            let Ok(receipt) =
                serde_json::from_slice::<tilo_actions::receipt::WorkspaceEffectReceipt>(&bytes)
            else {
                return false;
            };
            if receipt.invocation.0.to_string() != invocation
                || !(receipt.actor.person_id() == Some(who.as_str())
                    || receipt.actor.agent_id().is_some()
                    || receipt.actor.app().is_some())
            {
                return false;
            }
        } else if !own(row) {
            return false;
        }
    }
    true
}

/// Whether `before` holds anything under the root key `key`.
fn holds_key(before: Option<&AutoCommit>, key: &str) -> bool {
    before.is_some_and(|before| before.get(ROOT, key).ok().flatten().is_some())
}

/// The bytes `doc` holds for one row of the map `key`, as stored; a value of another shape is
/// what it prints. `None` when nothing is held there.
fn row_held(doc: Option<&AutoCommit>, key: &str, row: &str) -> Option<Vec<u8>> {
    let doc = doc?;
    let (Value::Object(_), rows) = doc.get(ROOT, key).ok().flatten()? else {
        return None;
    };
    match doc.get(&rows, row).ok().flatten()? {
        (Value::Scalar(value), _) => match value.as_ref() {
            ScalarValue::Bytes(bytes) => Some(bytes.clone()),
            other => Some(format!("{other:?}").into_bytes()),
        },
        (Value::Object(kind), _) => Some(format!("{kind:?}").into_bytes()),
    }
}

/// The patches `after` reads against `before`, read once for a whole admission.
/// Neither document is copied: an admission reads both as committed.
pub(crate) fn patches_of(before: Option<&AutoCommit>, after: &AutoCommit) -> Vec<automerge::Patch> {
    let from = before.map(AutoCommit::committed_heads).unwrap_or_default();
    after
        .committed_document()
        .diff(&from, &after.committed_heads())
}

/// Whether every write refusal the patches change is `person`'s own device `device`'s: in that
/// device's own row of the key, and each verdict it writes there signed by it. A refusal is its
/// recorder's verdict; no other device keeps, rewrites or clears it.
pub(crate) fn refusal_slices_in(
    patches: &[automerge::Patch],
    after: &AutoCommit,
    before: Option<&AutoCommit>,
    person: Option<&[u8; 32]>,
    device: Option<&[u8; 32]>,
    entries: Option<&std::collections::BTreeSet<String>>,
) -> bool {
    device_rows_kept_in(
        patches,
        after,
        before,
        WRITE_REFUSALS,
        (person, device),
        entries,
        &|bytes, device| {
            postcard::from_bytes::<neighbour_wire::WriteRefusal>(bytes)
                .is_ok_and(|refusal| refusal.by == *device && refusal.signed_by(device))
        },
    )
}

/// [`refusal_slices_in`] for the checks a device gave.
pub(crate) fn checkpoint_check_slices_in(
    patches: &[automerge::Patch],
    after: &AutoCommit,
    before: Option<&AutoCommit>,
    person: Option<&[u8; 32]>,
    device: Option<&[u8; 32]>,
    entries: Option<&std::collections::BTreeSet<String>>,
) -> bool {
    device_rows_kept_in(
        patches,
        after,
        before,
        crate::CHECKPOINT_CHECKS_KEY,
        (person, device),
        entries,
        &crate::state::checkpoint_check_kept_by,
    )
}

/// Whether every value the patches change under `key`, a map of rows
/// `{<person>/<device> → {<entry> → bytes}}`, is in `person`'s device `device`'s row, each kept
/// value one `valid` says that device signed. `entries` are the rows the writing device's own
/// changes name.
fn device_rows_kept_in(
    patches: &[automerge::Patch],
    after: &AutoCommit,
    before: Option<&AutoCommit>,
    key: &str,
    (person, device): (Option<&[u8; 32]>, Option<&[u8; 32]>),
    entries: Option<&std::collections::BTreeSet<String>>,
    valid: &dyn Fn(&[u8], &[u8; 32]) -> bool,
) -> bool {
    use automerge::patches::PatchAction;
    use automerge::{Prop, Value as Plain};
    for patch in patches {
        let mut keys: Vec<String> = Vec::new();
        let mut nested = true;
        for (_, prop) in &patch.path {
            match prop {
                Prop::Map(key) => keys.push(key.clone()),
                Prop::Seq(_) => {
                    nested = false;
                    break;
                }
            }
        }
        let value = match &patch.action {
            PatchAction::PutMap { key, value, .. } => {
                keys.push(key.clone());
                Some(&value.0)
            }
            PatchAction::DeleteMap { key } => {
                keys.push(key.clone());
                None
            }
            PatchAction::Conflict { prop } | PatchAction::Increment { prop, .. } => match prop {
                Prop::Map(key) => {
                    keys.push(key.clone());
                    None
                }
                Prop::Seq(_) => {
                    nested = false;
                    None
                }
            },
            _ => {
                nested = false;
                None
            }
        };
        if keys.first().map(String::as_str) != Some(key) {
            // Some other key: other rules decide it. A change to this key's
            // own shape never leaves it, so `nested` false here means it was
            // never this key.
            continue;
        }
        if !nested {
            return false;
        }
        if keys.len() == 1 {
            // The map under the key: made once, where none was held; every refuser writes into
            // it, and no one takes it away or makes it again over the rows it holds.
            if !matches!(value, Some(Plain::Object(_))) || holds_key(before, key) {
                return false;
            }
            continue;
        }
        let (Some(person), Some(device)) = (person, device) else {
            // A sender the receiver cannot name as a person files no verdict.
            return false;
        };
        let row = keys.get(1).map_or("", String::as_str);
        // A batch carries several devices' rows: this signer's check reads its own changes' rows
        // alone, and another device's row is judged with the change that writes it.
        if entries.is_some_and(|rows| !rows.contains(row)) {
            continue;
        }
        // A removal takes a removed device's rows with it, whole row or single value: clearing
        // them is the removal's, and nothing else writes or clears them.
        let clears_removed = value.is_none() && removed_row(after, before, row);
        if clears_removed {
            continue;
        }
        let own_row = row == format!("{}/{}", hex::encode(person), hex::encode(device));
        if !own_row {
            return false;
        }
        match keys.len() {
            // The device's own row.
            2 => {
                if !matches!(value, Some(Plain::Object(_))) {
                    return false;
                }
            }
            // A write that lands retires the recorder's verdict. Only a deletion
            // of one entry in its own row does so, never a conflict or increment.
            3 if key == WRITE_REFUSALS
                && matches!(&patch.action, PatchAction::DeleteMap { .. }) => {}
            // A kept value is that device's, over exactly its bytes.
            3 => {
                let Some(Plain::Scalar(value)) = value else {
                    return false;
                };
                let ScalarValue::Bytes(bytes) = value.as_ref() else {
                    return false;
                };
                if !valid(bytes, device) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

/// What one who only reads a workspace may still change in it: their own effect
/// receipts and history anchors ([`effect_slices_kept`]), their own write
/// refusals ([`refusal_slices_in`]), their own checkpoint checks
/// ([`checkpoint_check_slices_in`]), and the membership operations they hold
/// (the shares they give among them)
/// — an operation is its author's, and one who only reads hands on what others
/// signed without admitting it.
pub(crate) const READER_WRITES: [&str; 5] = [
    EFFECT_RECEIPTS,
    EFFECT_HISTORY,
    WRITE_REFUSALS,
    crate::CHECKPOINT_CHECKS_KEY,
    crate::members::MEMBERS_KEY,
];

/// Whether `after` differs from `before` only in what one who only reads
/// the workspace may change in it ([`READER_WRITES`]).
#[must_use]
pub fn only_reader_writes_differ(before: Option<&AutoCommit>, after: &AutoCommit) -> bool {
    only_keys_differ(before, after, &READER_WRITES)
}

/// Whether `after` differs from `before` only under the root keys `keys`
/// and the membership operations' own keys.
#[must_use]
pub fn only_keys_differ(before: Option<&AutoCommit>, after: &AutoCommit, keys: &[&str]) -> bool {
    use automerge::{Prop, patches::PatchAction};
    let mut after = after.clone();
    let from = before
        .map(|doc| doc.clone().get_heads())
        .unwrap_or_default();
    let to = after.get_heads();
    after.diff(&from, &to).iter().all(|patch| {
        let key = match patch.path.first() {
            Some((_, Prop::Map(key))) => Some(key.as_str()),
            Some((_, Prop::Seq(_))) => None,
            None => match &patch.action {
                PatchAction::PutMap { key, .. } | PatchAction::DeleteMap { key } => {
                    Some(key.as_str())
                }
                PatchAction::Conflict {
                    prop: Prop::Map(key),
                }
                | PatchAction::Increment {
                    prop: Prop::Map(key),
                    ..
                } => Some(key.as_str()),
                _ => None,
            },
        };
        key.is_some_and(|key| keys.contains(&key) || crate::members::op::keyed(key).is_some())
    })
}

/// Whether `new` carries different evidence than `prior` for one invocation.
/// Equal bytes are the same receipt and are never decoded; only a differing
/// encoding is compared by value, so re-encoding the same JSON is no rewrite.
fn receipt_rewritten(prior: &[u8], new: &[u8]) -> bool {
    prior != new
        && match (decode_receipt(prior), decode_receipt(new)) {
            (Some(prior), Some(new)) => prior != new,
            // Unreadable on either side: no evidence to rewrite, as before.
            _ => false,
        }
}

/// Effect receipts are immutable by value; omission cannot erase old evidence.
///
/// Compares the stored bytes of each receipt `before` holds against the same
/// row in `after`; a receipt is decoded only when its bytes changed.
pub fn immutable_receipts(before: Option<&AutoCommit>, after: &AutoCommit) -> bool {
    let Some(before) = before else {
        return true;
    };
    let Some((_, log)) = after.get(ROOT, EFFECT_RECEIPTS).ok().flatten() else {
        return true;
    };
    visit_row_bytes(before, EFFECT_RECEIPTS, |row, prior| {
        let rewritten = after
            .get(&log, row)
            .ok()
            .flatten()
            .is_some_and(|(value, _)| {
                matches!(value, Value::Scalar(value)
                    if matches!(value.as_ref(), ScalarValue::Bytes(new) if receipt_rewritten(prior, new)))
            });
        if rewritten { Err(()) } else { Ok(()) }
    })
    .is_ok()
}

/// Record every effect receipt `doc` carries in `log`, the receipts this
/// peer has admitted for the workspace's lifetime. A receipt the log already holds
/// byte-for-byte costs one comparison; a new one is decoded once (an unreadable
/// receipt is not evidence and is not recorded) and stored as received, never
/// re-encoded.
///
/// # Errors
///
/// [`WorkspaceRefusal::ReceiptImmutable`] when `doc` rewrites a receipt the log
/// holds; `log` may then be partly updated and must be discarded.
pub(crate) fn admit_receipts(
    log: &mut BTreeMap<String, Vec<u8>>,
    doc: &AutoCommit,
) -> Result<(), WorkspaceRefusal> {
    visit_row_bytes(doc, EFFECT_RECEIPTS, |row, bytes| {
        let key = receipt_invocation(row);
        let Some(prior) = log.get(key) else {
            if decode_receipt(bytes).is_some() {
                log.insert(key.to_owned(), bytes.to_vec());
            }
            return Ok(());
        };
        if receipt_rewritten(prior, bytes) {
            return Err(WorkspaceRefusal::ReceiptImmutable);
        }
        Ok(())
    })
}

/// The identity row the workspace `doc` holds for `device`, decoded: its certificate and the
/// delegation it carries, when it is a delegate's.
pub(crate) fn signer_row(doc: &AutoCommit, device: &[u8; 32]) -> Option<crate::state::DeviceRow> {
    signer_row_at(doc, device, None)
}

/// [`signer_row`] as the row stood at `heads` (now, with none).
fn signer_row_at(
    doc: &AutoCommit,
    device: &[u8; 32],
    heads: Option<&[automerge::ChangeHash]>,
) -> Option<crate::state::DeviceRow> {
    let key = hex::encode(device);
    let Some(ScalarValue::Bytes(bytes)) = winner_at(doc, "peer_identities_v1", &key, heads) else {
        return None;
    };
    let mut row = crate::state::DeviceRow::decode(&bytes).ok()?;
    crate::marks::of(doc, heads, &key).apply(&mut row);
    Some(row)
}

/// The scalar that wins under `entry` of the map `doc` keeps at `key`, as it stood at `heads`
/// (now, with none): one entry read, at any past of the document.
pub(crate) fn winner_at(
    doc: &AutoCommit,
    key: &str,
    entry: &str,
    heads: Option<&[automerge::ChangeHash]>,
) -> Option<ScalarValue> {
    let read = |object: &automerge::ObjId, prop: &str| match heads {
        Some(heads) => doc.get_at(object, prop, heads),
        None => doc.get(object, prop),
    };
    let (Value::Object(_), map) = read(&ROOT, key).ok().flatten()? else {
        return None;
    };
    match read(&map, entry).ok().flatten()? {
        (Value::Scalar(value), _) => Some(value.into_owned()),
        (Value::Object(_), _) => None,
    }
}

/// Whether `entry`, a slice row keyed `<person>/<device>`, is a device this candidate takes out of
/// the workspace: the identity row `judged` holds for it is marked removed, or the change took the
/// row away, where `before` held it in. A removal clears the verdicts and checks the removed device
/// kept, and nobody else writes or clears them, then or later; the row's person must be the person
/// that row names.
fn removed_row(judged: &AutoCommit, before: Option<&AutoCommit>, entry: &str) -> bool {
    let Some((row_person, row_device)) = entry.split_once('/') else {
        return false;
    };
    let Some(device) = tilo_failure::ignored!(
        "an entry naming no device key names no removed row",
        hex::decode(row_device).ok()
    )
    .and_then(|bytes| <[u8; 32]>::try_from(bytes.as_slice()).ok()) else {
        return false;
    };
    let held = signer_row(judged, &device);
    let was = before.and_then(|before| signer_row(before, &device));
    let gone = match &held {
        Some(row) => row.removed,
        None => was.is_some(),
    } && !was.as_ref().is_some_and(|row| row.removed);
    gone && held
        .or(was)
        .is_some_and(|row| row_person == hex::encode(row.device_cert.user_public_key))
}

/// The changes that wrote the removals of `device` `judged` holds unanswered: what any of them had
/// seen is what the device wrote as a member.
pub(crate) fn removal_of(judged: &AutoCommit, device: &[u8; 32]) -> Vec<automerge::ChangeHash> {
    crate::marks::removals(judged, device)
}

/// The changes of the batch in `head`'s past, `head` included, as `deps` names each one's past.
/// A change `before` held is not in it, nor anything before that.
fn past_of(
    head: automerge::ChangeHash,
    deps: &BTreeMap<automerge::ChangeHash, &[automerge::ChangeHash]>,
) -> std::collections::BTreeSet<automerge::ChangeHash> {
    let mut seen = std::collections::BTreeSet::new();
    let mut next = vec![head];
    while let Some(hash) = next.pop() {
        if let Some(parents) = deps.get(&hash)
            && seen.insert(hash)
        {
            next.extend(parents.iter().copied());
        }
    }
    seen
}

/// The workspace as the document an admission judges by holds it, each part read once.
pub(crate) struct Held<'a> {
    doc: &'a AutoCommit,
    workspace: &'a str,
    policy: std::cell::OnceCell<std::sync::Arc<tilo_action_policy::WorkspacePolicy>>,
    keeping: std::cell::OnceCell<Vec<crate::join::TransportHint>>,
    /// Each signer's row as held, and its standing at the admission's time: read once for every
    /// check that asks.
    standing: std::cell::RefCell<BTreeMap<[u8; 32], Option<HeldStanding>>>,
    /// The rules as each past a change was written on held them, read once per past.
    past_policy: std::cell::RefCell<BTreeMap<Vec<automerge::ChangeHash>, Option<PolicyRef>>>,
}

type PolicyRef = std::sync::Arc<tilo_action_policy::WorkspacePolicy>;

/// A signer's row as the held document holds it, and its standing at the admission's time.
type HeldStanding = (
    crate::state::DeviceRow,
    Option<crate::state::SignerStanding>,
);

impl<'a> Held<'a> {
    pub(crate) fn new(doc: &'a AutoCommit, workspace: &'a str) -> Self {
        Self {
            doc,
            workspace,
            policy: std::cell::OnceCell::new(),
            keeping: std::cell::OnceCell::new(),
            standing: std::cell::RefCell::default(),
            past_policy: std::cell::RefCell::default(),
        }
    }

    /// `device`'s row as held and its standing at `now_ns`, read once per admission.
    fn standing_of(&self, device: &[u8; 32], now_ns: u64) -> Option<HeldStanding> {
        self.standing
            .borrow_mut()
            .entry(*device)
            .or_insert_with(|| {
                let row = signer_row(self.doc, device)?;
                let grant = crate::state::workspace_grants::grant_at(self.doc, device, None);
                let standing = tilo_failure::ignored!(
                    "a signer whose row grants no access holds no standing, and is judged so",
                    crate::state::signer_access(
                        &row,
                        self.workspace,
                        (now_ns, None),
                        grant.as_ref(),
                    )
                    .ok()
                );
                Some((row, standing))
            })
            .clone()
    }

    fn policy(&self) -> &std::sync::Arc<tilo_action_policy::WorkspacePolicy> {
        self.policy
            .get_or_init(|| std::sync::Arc::new(policy_of(self.doc, self.workspace)))
    }

    fn keeping(&self) -> &[crate::join::TransportHint] {
        self.keeping
            .get_or_init(|| crate::state::keeping_devices_of(self.doc))
    }

    /// Whether the signer of `change` may take a device of `person` out: a device of that
    /// person, or of one who holds `REMOVE_MEMBER`, as the change's own past held the workspace.
    /// An end its writer had not seen is not held against it, on any copy. A base's change has
    /// no past and is judged as held.
    fn may_remove(
        &self,
        candidate: &AutoCommit,
        change: &automerge::Change,
        person: &[u8; 32],
        now_ns: u64,
    ) -> bool {
        let Some(signer) = signature::signer_of(change) else {
            return false;
        };
        let at = Some(change.deps()).filter(|deps| !deps.is_empty());
        let read = match at {
            None => self.standing_of(&signer, now_ns),
            Some(at) => signer_row_at(candidate, &signer, Some(at)).map(|row| {
                let grant = crate::state::workspace_grants::grant_at(candidate, &signer, Some(at));
                let standing = tilo_failure::ignored!(
                    "a signer whose row grants no access holds no standing, and is judged so",
                    crate::state::signer_access(
                        &row,
                        self.workspace,
                        (now_ns, None),
                        grant.as_ref(),
                    )
                    .ok()
                );
                (row, standing)
            }),
        };
        let Some((row, standing)) = read else {
            return false;
        };
        if row.device_cert.user_public_key == *person {
            return true;
        }
        let Some(standing) = standing else {
            return false;
        };
        let policy = match at {
            Some(at) if at != automerge::transaction::Transactable::base_heads(self.doc) => {
                let past = self
                    .past_policy
                    .borrow_mut()
                    .entry(at.to_vec())
                    .or_insert_with(|| {
                        let past = candidate.committed_document().fork_at(at).ok()?;
                        Some(std::sync::Arc::new(policy_of(
                            &AutoCommit::from(past),
                            self.workspace,
                        )))
                    })
                    .clone();
                let Some(past) = past else {
                    return false;
                };
                past
            }
            _ => std::sync::Arc::clone(self.policy()),
        };
        let access = signer_access_under(&policy, &standing, &row);
        let cx = tilo_action_policy::Context::at_secs(now_ns / 1_000_000_000);
        access
            .policy
            .check_action(
                &access.authority(),
                tilo_action_policy::roles::governance::REMOVE_MEMBER,
                &cx,
                false,
            )
            .is_ok()
    }

    /// The devices among `signed` that publish the workspace's checkpoints with no operation
    /// naming them: each one whose person holds `SETTINGS` here.
    pub(crate) fn checkpoint_publishers(
        &self,
        now_ns: u64,
        signed: &std::collections::BTreeMap<[u8; 32], Vec<SignedChange>>,
    ) -> std::collections::BTreeSet<[u8; 32]> {
        signed
            .keys()
            .filter(|device| {
                let Some((row, standing)) = self.standing_of(device, now_ns) else {
                    return false;
                };
                standing.is_some_and(|standing| {
                    let access = signer_access_under(self.policy(), &standing, &row);
                    let cx = tilo_action_policy::Context::at_secs(now_ns / 1_000_000_000);
                    access
                        .policy
                        .check_action(
                            &access.authority(),
                            tilo_action_policy::roles::governance::SETTINGS,
                            &cx,
                            false,
                        )
                        .is_ok()
                })
            })
            .copied()
            .collect()
    }
}

/// What `standing`, read from `row`, may do under `policy`.
fn signer_access_under(
    policy: &std::sync::Arc<tilo_action_policy::WorkspacePolicy>,
    standing: &crate::state::SignerStanding,
    row: &crate::state::DeviceRow,
) -> tilo_action_policy::MemberAccess {
    let person = hex::encode(standing.person);
    let foreign = row.device_cert.capabilities.foreign && !policy.is_owner(&person);
    crate::state::access_of(
        std::sync::Arc::clone(policy),
        (
            person,
            foreign,
            standing.agent.clone(),
            row.device_cert.capabilities.workspace_name(),
        ),
    )
}

/// Whether every change `signed` names writes only what its own signer may: its role, the
/// checkpoints its person keeps, and its own device's rows of the per-device slices. Every check
/// reads each change's signer, never the device that carried it. Its row and standing are read as
/// the change's own past held the workspace: as `held` holds it when that past is what `before`
/// holds ([`SignedChange::held_past`]), and otherwise as it stood at the change's own
/// dependencies, so an end the writer had not seen is not held against what it wrote. Its role is
/// judged under the rules `held` holds first, and under its past's only where those refuse: a
/// demotion the writer had not seen is not held against it, and a promotion it had not seen
/// counts for it too.
///
/// A device that `held` marks removed, or that the batch's own removal marks, wrote as a member
/// only what its removal had seen: anything else of it is refused
/// ([`WorkspaceRefusal::RemovedSigner`]).
pub(crate) fn signers_permitted(
    input: &crate::workspace::WorkspaceAdmission<'_>,
    held: &Held<'_>,
    candidate: &AutoCommit,
    signed: &std::collections::BTreeMap<[u8; 32], Vec<SignedChange>>,
) -> Result<(), WorkspaceRefusal> {
    let generation = base::generation(held.doc);
    // What the batch changed against what is held, read once and only when a signer writes one of
    // the per-device slices: every signer's rows are read from the same patches.
    let patches = std::cell::OnceCell::new();
    let deps: BTreeMap<automerge::ChangeHash, &[automerge::ChangeHash]> = signed
        .values()
        .flatten()
        .map(|change| (change.change.hash(), change.change.deps()))
        .collect();
    for (device, changes) in signed {
        // A base's own change is its compactor's, judged by [`compaction`].
        let changes: Vec<&SignedChange> = changes
            .iter()
            .filter(|change| !(generation > 0 && change.change.deps().is_empty()))
            .collect();
        if changes.is_empty() {
            continue;
        }
        let judge = Signer {
            input,
            held,
            candidate,
            patches: &patches,
            device: *device,
        };
        let removals = removal_of(held.doc, device);
        if !removals.is_empty() {
            let seen: std::collections::BTreeSet<_> = removals
                .iter()
                .flat_map(|removal| past_of(*removal, &deps))
                .collect();
            if changes
                .iter()
                .any(|change| !seen.contains(&change.change.hash()))
            {
                return Err(WorkspaceRefusal::RemovedSigner);
            }
            // What its removal had seen it wrote as a member: its own rows are its own.
            let row = signer_row(held.doc, device).ok_or(WorkspaceRefusal::RemovedSigner)?;
            judge.slices_kept(&written_by(&changes), &row.device_cert.user_public_key)?;
            continue;
        }
        // A removal the batch brings with the device's own changes is judged as one held already:
        // what it had not seen of the device is refused, whichever batch brought either.
        let removals: Vec<_> = removal_of(candidate, device)
            .into_iter()
            .filter(|removal| deps.contains_key(removal))
            .collect();
        if !removals.is_empty() {
            let seen: std::collections::BTreeSet<_> = removals
                .iter()
                .flat_map(|removal| past_of(*removal, &deps))
                .collect();
            if changes
                .iter()
                .any(|change| !seen.contains(&change.change.hash()))
            {
                return Err(WorkspaceRefusal::RemovedSigner);
            }
        }
        let (now, then): (Vec<_>, Vec<_>) =
            changes.into_iter().partition(|change| change.held_past);
        if !now.is_empty() {
            judge.judged(None, &now)?;
        }
        for change in then {
            // A first copy's founding change has no past: its signer is judged as the workspace
            // it founds lists it.
            let founding = [change.change.hash()];
            let at = if input.before.is_none() && change.change.deps().is_empty() {
                &founding[..]
            } else {
                change.change.deps()
            };
            judge.judged(Some(at), &[change])?;
        }
    }
    Ok(())
}

/// Where every change of `signed` writes, folded into one: what a batch's applied changes touch.
pub(crate) fn touched_by(
    signed: &std::collections::BTreeMap<[u8; 32], Vec<SignedChange>>,
) -> BTreeMap<String, rows::Wrote> {
    written_by(&signed.values().flatten().collect::<Vec<_>>()).keys()
}

/// The signers whose changes write any root key starting with `prefix`.
pub(crate) fn signers_writing_prefix(
    signed: &std::collections::BTreeMap<[u8; 32], Vec<SignedChange>>,
    prefix: &str,
) -> Vec<[u8; 32]> {
    signed
        .iter()
        .filter(|(_, changes)| {
            changes.iter().any(|signed| {
                signed
                    .written
                    .keys()
                    .keys()
                    .any(|key| key.starts_with(prefix))
            })
        })
        .map(|(signer, _)| *signer)
        .collect()
}

/// Where `changes` write, folded into one.
fn written_by(changes: &[&SignedChange]) -> rows::Written {
    let mut written = rows::Written::default();
    for change in changes {
        written.merge(&change.written);
    }
    written
}

/// Whether `stored`, the bytes of the row `renewed` decodes from, are `held` with `renewed`'s
/// certificate and nothing else: compared as stored, so nothing a decode passes over rides along.
fn only_certificate_differs(
    held: &crate::state::DeviceRow,
    renewed: &crate::state::DeviceRow,
    stored: &[u8],
) -> bool {
    let mut expected = held.clone();
    expected.device_cert = renewed.device_cert.clone();
    expected.encode().is_ok_and(|expected| expected == stored)
}

/// Whether `candidate` keeps every revocation and every removed mark the device rows of `before`
/// carry, where `touched` says the batch wrote them: a revocation or a removal is never taken
/// back by a later write. The marks beside the rows stay as they were ([`crate::marks::kept`]),
/// a row carrying one stays in, and a removal is answered only by the batch's own readmission of
/// the device ([`crate::members::MembershipOpCommand::Readmit`], judged with the batch's
/// operations).
///
/// # Errors
/// A row of `before` that carries one loses it.
pub(crate) fn marks_kept(
    before: &AutoCommit,
    candidate: &AutoCommit,
    touched: &BTreeMap<String, rows::Wrote>,
    workspace: &str,
) -> Result<(), WorkspaceRefusal> {
    crate::marks::kept(before, candidate, touched)?;
    // Only the rows the batch wrote are read, never the whole member list.
    let devices: Vec<String> = match touched.get("peer_identities_v1") {
        None => return Ok(()),
        Some(rows::Wrote::Whole) => governance_of(Some(before)).identities.into_keys().collect(),
        Some(rows::Wrote::Entries(entries)) => entries.iter().cloned().collect(),
    };
    let kept = |message: &str| WorkspaceRefusal::Membership(message.to_owned());
    // A row as every reader reads it, with the marks beside it.
    let row =
        |doc: &AutoCommit, device: &str| match winner_at(doc, "peer_identities_v1", device, None) {
            Some(ScalarValue::Bytes(bytes)) => Some(crate::state::DeviceRow::decode(
                &crate::marks::merged(doc, None, device, bytes),
            )),
            _ => None,
        };
    let mut readmitted = None;
    for device in &devices {
        let Some(was) = row(before, device)
            .and_then(Result::ok)
            .filter(|was| was.removed || !was.revocations.is_empty())
        else {
            continue;
        };
        let Some(is) = row(candidate, device) else {
            return Err(kept(
                "a device row that carries a revocation or a removal stays",
            ));
        };
        let is = is.map_err(|error| WorkspaceRefusal::Malformed(error.to_string()))?;
        if !was
            .revocations
            .iter()
            .all(|entry| is.revocations.contains(entry))
        {
            return Err(kept("a revocation the workspace carries stays"));
        }
        if was.removed && !is.removed {
            let readmitted =
                readmitted.get_or_insert_with(|| readmissions(before, candidate, workspace));
            if !readmitted.iter().any(|(by, _)| by == device) {
                return Err(kept("a removed device comes back only by a readmission"));
            }
        }
    }
    Ok(())
}

/// Whether each mark the batch adds against a device is its writer's to write, as `held`
/// judges its writers at `now_ns` ([`crate::marks::judged`]); `rebased`, a base's.
///
/// # Errors
/// A mark its writer may not write.
pub(crate) fn marks_judged(
    held: &Held<'_>,
    (before, candidate): (&AutoCommit, &AutoCommit),
    touched: &BTreeMap<String, rows::Wrote>,
    now_ns: u64,
    rebased: bool,
) -> Result<(), WorkspaceRefusal> {
    crate::marks::founded_kept(before, candidate, rebased)?;
    if !touched.contains_key(crate::marks::FIELD_V1) {
        return Ok(());
    }
    let readmitted = readmissions(before, candidate, held.workspace);
    let may_remove = |change: &automerge::Change, person: &[u8; 32]| {
        held.may_remove(candidate, change, person, now_ns)
    };
    crate::marks::judged(
        before,
        candidate,
        touched,
        &crate::marks::Judge {
            may_remove: &may_remove,
            readmitted: &readmitted,
            own_past: !rebased,
        },
    )
}

/// The devices the operations `candidate` adds to `before` readmit, each hex, with the removals
/// each operation signs as answered.
fn readmissions(
    before: &AutoCommit,
    candidate: &AutoCommit,
    workspace: &str,
) -> std::collections::BTreeSet<(String, Vec<String>)> {
    let held = crate::members::ops(before, workspace);
    crate::members::ops(candidate, workspace)
        .into_iter()
        .filter(|(id, _)| !held.contains_key(id))
        .filter_map(|(_, op)| match &op.command {
            crate::members::MembershipOpCommand::Readmit {
                device, answered, ..
            } => Some((hex::encode(device), answered.clone())),
            _ => None,
        })
        .collect()
}

/// Every revocation the device rows of `doc` at `at` (now, with none) carry, each checked against
/// its root: what refuses a certificate there. `None` when `doc` holds no such past.
fn revocations_at(
    doc: &AutoCommit,
    at: Option<&[automerge::ChangeHash]>,
) -> Option<tilo_user_identity::RevocationList> {
    let past;
    let doc = match at {
        None => doc,
        Some(at) => {
            past = AutoCommit::from(doc.committed_document().fork_at(at).ok()?);
            &past
        }
    };
    let mut revoked = tilo_user_identity::RevocationList::new();
    let rows = governance_of(Some(doc)).identities.into_values();
    for row in rows.filter_map(|bytes| {
        tilo_failure::ignored!(
            "a device row that does not decode carries no revocation",
            crate::state::DeviceRow::decode(&bytes).ok()
        )
    }) {
        for entry in row.revocations {
            // An entry its root did not sign revokes nothing.
            revoked.insert(entry).ok();
        }
    }
    Some(revoked)
}

/// One signer of a batch, judged by [`signers_permitted`].
struct Signer<'a, 'b> {
    input: &'a crate::workspace::WorkspaceAdmission<'b>,
    held: &'a Held<'b>,
    candidate: &'a AutoCommit,
    patches: &'a std::cell::OnceCell<Vec<automerge::Patch>>,
    device: [u8; 32],
}

impl Signer<'_, '_> {
    /// Judge `changes`, the signer's, as the workspace stood at `at` (as held, with none).
    fn judged(
        &self,
        at: Option<&[automerge::ChangeHash]>,
        changes: &[&SignedChange],
    ) -> Result<(), WorkspaceRefusal> {
        let written = written_by(changes);
        let keys = written.keys();
        let doc = if at.is_some() {
            self.candidate
        } else {
            self.held.doc
        };
        // The row the workspace held for the signer; a device it does not list yet is whom the
        // operation its change carries names, and its certificate.
        let authored = changes.iter().find_map(|change| {
            change
                .author
                .clone()
                .filter(|author| author.device_public_key == self.device)
        });
        // As held, the row and its standing are read once for every check of the admission.
        let held = match at {
            None => self.held.standing_of(&self.device, self.input.now_ns),
            Some(_) => None,
        };
        let read = held.or_else(|| {
            let row = signer_row_at(doc, &self.device, at)
                .or_else(|| authored.map(crate::state::DeviceRow::bare))?;
            let grant = crate::state::workspace_grants::grant_at(doc, &self.device, at);
            let standing = self.standing_under(&row, grant.as_ref());
            Some((row, standing))
        });
        // A device the workspace does not list writes its own admission, and the operation it
        // signs is judged as every author's is.
        let Some((row, standing)) = read.filter(|(row, _)| !row.removed) else {
            return own_admission(keys.keys())
                .then_some(())
                .ok_or(WorkspaceRefusal::WriteForbidden);
        };
        let (row, standing) = match standing {
            Some(standing) => (row, standing),
            None => self.renewal((doc, at), &written, &row)?,
        };
        // A first copy holds no rules to judge a role by: what its changes write of the slices is
        // still each signer's own.
        if self.input.before.is_some()
            && let Err(refusal) = self.role_permits(self.held.policy(), &standing, &row, &keys)
        {
            // A change written on a past the held document has moved on from is judged as that
            // past stood: a demotion its writer had not seen is not held against it.
            let past = at
                .and_then(|at| self.candidate.committed_document().fork_at(at).ok())
                .ok_or(refusal)?;
            let policy =
                std::sync::Arc::new(policy_of(&AutoCommit::from(past), self.input.workspace));
            self.role_permits(&policy, &standing, &row, &keys)?;
        }
        self.slices_kept(&written, &standing.person)
    }

    /// The standing of `row` with `grant`, at the admission's time.
    fn standing_under(
        &self,
        row: &crate::state::DeviceRow,
        grant: Option<&collab_types::workspace_grant::WorkspaceGrant>,
    ) -> Option<crate::state::SignerStanding> {
        crate::state::signer_access(row, self.input.workspace, (self.input.now_ns, None), grant)
            .ok()
    }

    /// The row `written` renews `held` with, and its standing. `held` is the signer's row as the
    /// change's past (`doc` at `at`, as held with none) has it, whose certificate stands for
    /// nothing now. A renewal writes the signer's own row with a later certificate of the same
    /// device from the same root and changes nothing else of it, so it stands only when the held
    /// row would with that certificate: under the grant and the revocations of the change's past,
    /// never ones the change writes itself.
    fn renewal(
        &self,
        (doc, at): (&AutoCommit, Option<&[automerge::ChangeHash]>),
        written: &rows::Written,
        held: &crate::state::DeviceRow,
    ) -> Result<(crate::state::DeviceRow, crate::state::SignerStanding), WorkspaceRefusal> {
        let own = hex::encode(self.device);
        let stored = written
            .entries_of("peer_identities_v1")
            .is_some_and(|entries| entries.contains(&own))
            .then(|| winner_at(self.candidate, "peer_identities_v1", &own, None))
            .flatten();
        let Some(ScalarValue::Bytes(stored)) = stored else {
            return Err(WorkspaceRefusal::WriteForbidden);
        };
        let renewed = crate::state::DeviceRow::decode(&stored)
            .ok()
            .filter(|row| {
                row.device_cert.renews(&held.device_cert)
                    && only_certificate_differs(held, row, &stored)
            })
            .ok_or(WorkspaceRefusal::WriteForbidden)?;
        if revocations_at(doc, at).is_none_or(|revoked| revoked.refuses(&renewed.device_cert)) {
            return Err(WorkspaceRefusal::WriteForbidden);
        }
        let grant = crate::state::workspace_grants::grant_at(doc, &self.device, at);
        let standing = self
            .standing_under(&renewed, grant.as_ref())
            .ok_or(WorkspaceRefusal::WriteForbidden)?;
        Ok((renewed, standing))
    }

    /// Whether the signer's role under `policy` permits writing `keys`: a role at all, undoable
    /// changes or only what one who reads writes, and `SETTINGS` for every checkpoint row. A
    /// device keeping the workspace writes its own address as its host, which the keeping-device
    /// path decides; everything else it writes is judged by its role as any device's is.
    fn role_permits(
        &self,
        policy: &std::sync::Arc<tilo_action_policy::WorkspacePolicy>,
        standing: &crate::state::SignerStanding,
        row: &crate::state::DeviceRow,
        keys: &BTreeMap<String, rows::Wrote>,
    ) -> Result<(), WorkspaceRefusal> {
        let keeps = self
            .held
            .keeping()
            .iter()
            .any(|hint| hint.host.device_public_key == self.device);
        let gated: Vec<&String> = keys
            .keys()
            .filter(|key| !(keeps && *key == crate::state::WORKSPACE_KEEPING_DEVICES_KEY))
            .collect();
        // A signer holding no role here writes only its own way in.
        if policy.role_of(&hex::encode(standing.person)).is_none() {
            return own_admission(gated)
                .then_some(())
                .ok_or(WorkspaceRefusal::WriteForbidden);
        }
        let access = signer_access_under(policy, standing, row);
        let authority = access.authority();
        let cx = tilo_action_policy::Context::at_secs(self.input.now_ns / 1_000_000_000);
        let path = tilo_action_policy::TreePath::workspace(self.input.workspace);
        let allows =
            |kind| authority.decide(&path, kind, &cx).answer == tilo_action_policy::Answer::Allow;
        if !gated.is_empty() && !allows(tilo_action_types::ActionKind::Undoable) {
            let reader_writes = gated.iter().all(|key| {
                READER_WRITES.contains(&key.as_str()) || crate::members::op::keyed(key).is_some()
            });
            if !allows(tilo_action_types::ActionKind::Read) || !reader_writes {
                return Err(WorkspaceRefusal::WriteForbidden);
            }
        }
        // A checkpoint row is published by a device whose own person holds `SETTINGS`: carrying an
        // operation along with it exempts nothing.
        if keys
            .keys()
            .any(|key| rows::CHECKPOINT_KEYS.contains(&key.as_str()))
            && access
                .policy
                .check_action(
                    &authority,
                    tilo_action_policy::roles::governance::SETTINGS,
                    &cx,
                    false,
                )
                .is_err()
        {
            return Err(WorkspaceRefusal::GovernanceWriter);
        }
        Ok(())
    }

    /// Whether the rows `written` holds of the per-device slices are `person`'s own device's: its
    /// own receipts and anchors, and its own verdicts and checks.
    fn slices_kept(
        &self,
        written: &rows::Written,
        person: &[u8; 32],
    ) -> Result<(), WorkspaceRefusal> {
        let keys = written.keys();
        if !keys.keys().any(|key| SLICE_KEYS.contains(&key.as_str())) {
            return Ok(());
        }
        let patches = self
            .patches
            .get_or_init(|| patches_of(self.input.before, self.candidate));
        let (before, after) = (self.input.before, self.candidate);
        if (keys.contains_key(EFFECT_RECEIPTS) || keys.contains_key(EFFECT_HISTORY))
            && !effect_slices_in(
                patches,
                after,
                before,
                Some(person),
                written.entries_of(EFFECT_RECEIPTS).as_ref(),
                written.entries_of(EFFECT_HISTORY).as_ref(),
            )
        {
            return Err(WorkspaceRefusal::ReceiptWriter);
        }
        let device = Some(&self.device);
        if keys.contains_key(WRITE_REFUSALS)
            && !refusal_slices_in(
                patches,
                after,
                before,
                Some(person),
                device,
                written.entries_of(WRITE_REFUSALS).as_ref(),
            )
        {
            return Err(WorkspaceRefusal::RefusalWriter);
        }
        if keys.contains_key(crate::CHECKPOINT_CHECKS_KEY)
            && !checkpoint_check_slices_in(
                patches,
                after,
                before,
                Some(person),
                device,
                written.entries_of(crate::CHECKPOINT_CHECKS_KEY).as_ref(),
            )
        {
            return Err(WorkspaceRefusal::CheckpointCheckWriter);
        }
        Ok(())
    }
}

/// The per-device slices: each device writes its own rows of them.
const SLICE_KEYS: [&str; 4] = [
    EFFECT_RECEIPTS,
    EFFECT_HISTORY,
    WRITE_REFUSALS,
    crate::CHECKPOINT_CHECKS_KEY,
];

/// Whether `keys` are only what a device writes of its own admission.
fn own_admission<'k>(keys: impl IntoIterator<Item = &'k String>) -> bool {
    keys.into_iter().all(|key| {
        admit::OWN_ADMISSION_KEYS.contains(&key.as_str())
            || crate::members::op::keyed(key).is_some()
    })
}
