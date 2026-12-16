//! A workspace's refusal of a write, kept in the refusing device's own slice
//! of the workspace document (under
//! [`WORKSPACE_WRITE_REFUSALS_KEY`]), checked by every
//! receiver through [`crate::workspace::refusal_slices_kept`].
//!
//! A refusal travels by the sync that already carries the workspace: the
//! refuser's own change reaches the write's author live or on catch-up,
//! survives restarts, and joins the write's history row. One verdict per route
//! and author, the highest sequence, on a rules document; one per refused write
//! on a store's document, each with its own reason: the verdict a device no
//! longer holds is deleted, so a write that later lands stops being shown as
//! missing.
use super::change_hashes::change_hashes;
use super::facades::{PeerWorkspace, PeerWorkspaceMut};
use super::{NeighbourMsg, SystemTime, now_ns};
use automerge::transaction::Transactable;
use automerge::{
    AutoCommit, ObjId, ObjType, ROOT, ReadDoc, ScalarValue, ScalarValueRef, Value, ValueRef,
};
use collab_types::signer::DeviceSigner;
use neighbour_wire::{RefusalReason, WriteRefusal};
use std::collections::BTreeSet;
use tilo_automerge::read::map_at;
use tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY;

/// A change a device refuses before it goes, as its author's session is told it: the document the
/// change writes, the changes it would have carried, and why — the same shape a server's refusal
/// of a change has, so a reader tells
/// one from the other by its words, never by which device spoke.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChangeRefused {
    /// The workspace the change was written in.
    pub workspace_id: String,
    /// The app whose document the change writes.
    pub app_id: String,
    /// The workspace the document belongs to, as the change named it.
    pub cluster_id: String,
    /// The document.
    pub document_id: String,
    /// The changes the refused change carried, as their hashes: what a reader withdraws and the
    /// author's history names as missing.
    pub changes: Vec<[u8; 32]>,
    /// Why, typed as a server's refusals are.
    pub refusal: tilo_server_protocol::refusal::Refusal,
    /// The refusing device's own words, kept as the filed verdict's detail.
    pub reason: String,
}

impl ChangeRefused {
    /// What `envelope`, a change of `document_id` of `app_id` in `workspace_id`, is refused as
    /// when the workspace's rules refuse it by `refusal`: the changes it carries — its claims,
    /// else those of its payload — and why, typed the way a server types its refusals and in
    /// `reason`, the refusing device's words.
    pub(crate) fn of(
        workspace_id: String,
        cluster_id: String,
        app_id: &str,
        document_id: &str,
        envelope: &collab_types::SignedOp,
        refusal: &collab_types::ReceiptRefusal,
        reason: String,
    ) -> Self {
        let mut changes: Vec<[u8; 32]> = envelope.claims.iter().map(|claim| claim.change).collect();
        if changes.is_empty() {
            changes = change_hashes(&envelope.payload);
        }
        Self {
            workspace_id,
            app_id: app_id.to_owned(),
            cluster_id,
            document_id: document_id.to_owned(),
            changes,
            refusal: match refusal {
                collab_types::ReceiptRefusal::NotGranted { .. }
                | collab_types::ReceiptRefusal::CallerNotGranted { .. } => {
                    tilo_server_protocol::refusal::Refusal::NotGranted(refusal.to_string())
                }
                collab_types::ReceiptRefusal::NotYourStep => {
                    tilo_server_protocol::refusal::Refusal::NotYourStep
                }
                other => tilo_server_protocol::refusal::Refusal::NotAllowed(other.to_string()),
            },
            reason,
        }
    }

    /// The class of the refusal, as its author is told it.
    #[must_use]
    pub const fn reason_class(&self) -> RefusalReason {
        use tilo_server_protocol::refusal::Refusal;
        match &self.refusal {
            Refusal::NotGranted(_)
            | Refusal::NotAllowed(_)
            | Refusal::WorkspaceDeleted
            | Refusal::Deleted(_)
            | Refusal::NotAMember(_)
            | Refusal::NotAdmitted => RefusalReason::Forbidden,
            Refusal::Revoked(_) | Refusal::DeviceRevoked => RefusalReason::Revoked,
            Refusal::NotReady | Refusal::Offline => RefusalReason::MissingDependency,
            Refusal::Full => RefusalReason::Full,
            Refusal::Invalid(_) => RefusalReason::Malformed,
            Refusal::Conflict => RefusalReason::Conflict,
            Refusal::Other(_) | Refusal::Listed => RefusalReason::Other,
            Refusal::NotYourStep => RefusalReason::NotYourStep,
        }
    }
}

impl std::fmt::Display for ChangeRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

/// The key every verdict on `author`'s writes of `record` of `app` is held under or begins with.
fn author_key(app: &str, record: &str, author: &[u8; 32]) -> String {
    format!("{app}:{record}:{}", hex::encode(author))
}

/// The key the verdict on `author`'s write `seq` of `record` of `app` is held under. A rules
/// document holds one verdict per author, so a later verdict about the same author replaces it.
/// A store's document is many records, and its store refuses each write's changes on their own:
/// each refused write keeps its own verdict, under its own reason.
fn entry_key(app: &str, record: &str, author: &[u8; 32], seq: u64) -> String {
    let key = author_key(app, record, author);
    if collab_types::is_store_document(record) {
        format!("{key}:{seq}")
    } else {
        key
    }
}

/// The verdicts `doc` holds in the refusal row `row` on `author`'s writes of `record` of `app`,
/// with the key each is held under. A verdict this build cannot read back names no write: the
/// others still read, and a landing write still settles them.
fn refusals_in_row(
    doc: &AutoCommit,
    row: &str,
    (app, record): (&str, &str),
    author: &[u8; 32],
) -> Vec<(String, WriteRefusal)> {
    let Some(entries) =
        map_at(doc, &ROOT, WORKSPACE_WRITE_REFUSALS_KEY).and_then(|rows| map_at(doc, &rows, row))
    else {
        return Vec::new();
    };
    let key = author_key(app, record, author);
    let mut held = Vec::new();
    // The keys of one author's verdicts on one record sort together from the bare key, so they
    // are read as one range of the row rather than with every verdict the row holds.
    let range = doc.map_range(&entries, key.clone()..);
    let ours = |entry: &str| {
        entry
            .strip_prefix(key.as_str())
            .map(|seq| seq.is_empty() || seq.starts_with(':'))
    };
    for item in range.map_while(|item| ours(&item.key).map(|ours| (ours, item))) {
        let (true, item) = item else { continue };
        let ValueRef::Scalar(ScalarValueRef::Bytes(bytes)) = item.value else {
            continue;
        };
        let Some(refusal) = tilo_failure::ignored!(
            "a verdict that does not read back names no write",
            postcard::from_bytes::<WriteRefusal>(&bytes).ok()
        ) else {
            continue;
        };
        // A record id may hold ':', so another record's key can begin with this one's: only a
        // verdict that names this route and author is one of them.
        if refusal.app == app && refusal.record == record && refusal.author == *author {
            held.push((item.key.into_owned(), refusal));
        }
    }
    held
}

/// The map `key` names under `parent`, made when it is not there yet: the row
/// of one device, which only that device writes.
fn map_for(doc: &mut AutoCommit, parent: &ObjId, key: &str) -> Result<ObjId, String> {
    match doc.get(parent, key).map_err(|e| e.to_string())? {
        Some((Value::Object(ObjType::Map), id)) => Ok(id),
        _ => doc
            .put_object(parent, key, ObjType::Map)
            .map_err(|e| e.to_string()),
    }
}

/// The keys of `author`'s verdicts `entries` holds, but `entry`'s.
fn verdicts_of(
    doc: &AutoCommit,
    entries: &ObjId,
    author: &[u8; 32],
    entry: &str,
) -> Result<Vec<String>, String> {
    let mut held = Vec::new();
    for key in doc.keys(entries) {
        if key != entry
            && held_refusal(doc, entries, &key)?.is_some_and(|verdict| verdict.author == *author)
        {
            held.push(key);
        }
    }
    Ok(held)
}

/// The verdict `key` holds under `entries`, when its bytes read as one.
fn held_refusal(
    doc: &AutoCommit,
    entries: &ObjId,
    key: &str,
) -> Result<Option<WriteRefusal>, String> {
    let Some((Value::Scalar(value), _)) = doc.get(entries, key).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let ScalarValue::Bytes(bytes) = value.as_ref() else {
        return Ok(None);
    };
    Ok(tilo_failure::ignored!(
        "bytes this build cannot read name no author to delete for",
        postcard::from_bytes::<WriteRefusal>(bytes).ok()
    ))
}

impl PeerWorkspace<'_> {
    /// Every refusal this workspace holds: this device's own verdicts and the
    /// ones about its writes. A verdict whose bytes this build cannot read, or
    /// that is not the verdict of the device holding it, is no refusal of
    /// anything and is left out.
    #[must_use]
    pub fn write_refusals(self) -> Vec<WriteRefusal> {
        let Some(doc) = self.peer.core.workspace_doc.as_deref() else {
            return Vec::new();
        };
        let Some(rows) = map_at(doc, &ROOT, WORKSPACE_WRITE_REFUSALS_KEY) else {
            return Vec::new();
        };
        let mut held = Vec::new();
        for row in doc.keys(&rows) {
            let Some((_, device)) = super::device_rows::person_and_device(&row) else {
                continue;
            };
            let device = hex::encode(device);
            let Some(entries) = map_at(doc, &rows, &row) else {
                continue;
            };
            for entry in doc.keys(&entries) {
                let Some((Value::Scalar(value), _)) = doc.get(&entries, &entry).ok().flatten()
                else {
                    continue;
                };
                let ScalarValue::Bytes(bytes) = value.as_ref() else {
                    continue;
                };
                let Ok(refusal) = postcard::from_bytes::<WriteRefusal>(bytes) else {
                    continue;
                };
                if hex::encode(refusal.by) == device && refusal.signed_by(&refusal.by) {
                    held.push(refusal);
                }
            }
        }
        held
    }

    /// [`Self::write_refusals`] on `author`'s writes of `record` of `app`: each device's row is
    /// read only where its verdicts on that record sort, so a view of one record reads none of the
    /// verdicts the workspace holds on its others.
    #[must_use]
    pub fn write_refusals_of(self, at: (&str, &str), author: [u8; 32]) -> Vec<WriteRefusal> {
        let doc = self.peer.core.workspace_doc.as_deref();
        let rows =
            doc.and_then(|doc| Some((doc, map_at(doc, &ROOT, WORKSPACE_WRITE_REFUSALS_KEY)?)));
        let Some((doc, rows)) = rows else {
            return Vec::new();
        };
        let rows = doc
            .keys(&rows)
            .filter_map(|row| Some((super::device_rows::person_and_device(&row)?.1, row)));
        rows.flat_map(|(device, row)| {
            refusals_in_row(doc, &row, at, &author)
                .into_iter()
                .map(move |r| (device, r.1))
        })
        .filter_map(|(device, refusal)| {
            (refusal.by == device && refusal.signed_by(&device)).then_some(refusal)
        })
        .collect()
    }

    /// Whether this device's own row files a verdict on the write `message` carries, or on an
    /// earlier write of its author to the same record: the landed write clears it, and a write no
    /// verdict names has nothing here to clear. A read, so the frame a link brings asks before the
    /// signed turn that clears one: a device that filed no verdict on a record's history runs
    /// no signed turn for it.
    #[must_use]
    pub fn files_write_refusal(
        self,
        caller: &tilo_user_identity::DeviceCert,
        message: &NeighbourMsg,
    ) -> bool {
        let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = message
        else {
            return false;
        };
        (self.own_write_refusals(caller, (app_id, document_id), *envelope.author.as_bytes()))
            .iter()
            .any(|filed| filed.seq <= envelope.seq)
    }

    /// Whether this device's own row files a verdict for good ([`RefusalReason::permanent`]) on
    /// the write `message` carries, or on a later write of its author to the same record: the
    /// write was judged and refused, its author was told, and no later attempt of it is
    /// admitted. A start's replay passes over it when the device keeps that its rules refused
    /// it, rather than judge it again. A writer this device held no certificate of is not
    /// settled so.
    #[must_use]
    pub fn refused_for_good(
        self,
        caller: &tilo_user_identity::DeviceCert,
        message: &NeighbourMsg,
    ) -> bool {
        let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = message
        else {
            return false;
        };
        (self.own_write_refusals(caller, (app_id, document_id), *envelope.author.as_bytes()))
            .iter()
            .any(|filed| {
                filed.by == caller.device_public_key
                    && filed.reason.permanent()
                    && filed.seq >= envelope.seq
            })
    }

    /// The verdicts this device, `caller`, filed on `author`'s writes of `record` of `app`, in
    /// its own row: at most one on a rules document, one per refused write on a store's. A
    /// verdict this build cannot read back is none.
    #[must_use]
    pub fn own_write_refusals(
        self,
        caller: &tilo_user_identity::DeviceCert,
        at: (&str, &str),
        author: [u8; 32],
    ) -> Vec<WriteRefusal> {
        let Some(doc) = self.peer.core.workspace_doc.as_deref() else {
            return Vec::new();
        };
        let row =
            super::device_rows::person_row_key(&caller.user_public_key, &caller.device_public_key);
        (refusals_in_row(doc, &row, at, &author).into_iter())
            .map(|(_, refusal)| refusal)
            .collect()
    }

    /// [`Self::own_write_refusals`] on the writes of `message`'s author to its record.
    #[must_use]
    pub fn own_refusals_of(
        self,
        caller: &tilo_user_identity::DeviceCert,
        message: &NeighbourMsg,
    ) -> Vec<WriteRefusal> {
        let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = message
        else {
            return Vec::new();
        };
        self.own_write_refusals(caller, (app_id, document_id), *envelope.author.as_bytes())
    }
}

impl PeerWorkspaceMut<'_> {
    /// Record this device's verdict `refusal` on another device's write, in
    /// the workspace's slice of this device's person, signed by `key`, the
    /// device's own. Answers whether the workspace changed. A verdict replaces
    /// the one held under the same key: on a rules document the author's
    /// verdict on the record, on a store's document the verdict on the same
    /// write. The held verdict stays when it is for good and the new one only
    /// waits, whatever their writes: a write that waits is judged again on a
    /// replay, and a verdict for good is what tells its author what is
    /// missing. Otherwise the held one stays when it is at a later write.
    pub fn record_own_write_refusal(
        self,
        caller: &tilo_user_identity::DeviceCert,
        refusal: &WriteRefusal,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let mut candidate = self
            .own_row_candidate(caller, key, now)?
            .ok_or("refusal workspace is absent")?;
        if refusal.by != caller.device_public_key {
            return Err("a refusal is its recorder's own verdict".into());
        }
        if refusal.workspace != self.peer.core.workspace {
            return Err("a refusal is this workspace's".into());
        }
        if !refusal.signed_by(&refusal.by) {
            return Err("a refusal is signed by the device that made it".into());
        }
        let bytes = postcard::to_allocvec(refusal).map_err(|error| error.to_string())?;
        let rows = super::workspace_map(&candidate, WORKSPACE_WRITE_REFUSALS_KEY)?;
        let entries = map_for(
            &mut candidate,
            &rows,
            &super::device_rows::person_row_key(&caller.user_public_key, &caller.device_public_key),
        )?;
        let entry = entry_key(&refusal.app, &refusal.record, &refusal.author, refusal.seq);
        if let Some(held) = held_refusal(&candidate, &entries, &entry)? {
            // A verdict is filed per write, so `held` is on this same write. A final decision on it
            // stays as it was first filed; one that waited, such as for the author's certificate,
            // gives way to the final one a replay reaches.
            let rank = |verdict: &WriteRefusal| (verdict.reason.permanent(), verdict.seq);
            if held.reason.permanent() || rank(&held) > rank(refusal) {
                return Ok(false);
            }
            // The same words about the same changes is the verdict already here: a write a device
            // refuses on every pass that retries it is filed once, not once per pass.
            if held.reason == refusal.reason && held.changes == refusal.changes {
                return Ok(false);
            }
        }
        // A removed member is told once that their writes are refused, not once for every write
        // their device can still deliver: one verdict on them is all this device keeps.
        if self.peer.governance().removed_device(refusal.author)
            && !verdicts_of(&candidate, &entries, &refusal.author, &entry)?.is_empty()
        {
            return Ok(false);
        }
        candidate
            .put(&entries, &entry, ScalarValue::Bytes(bytes))
            .map_err(|e| e.to_string())?;
        // A device the person revoked is told once why its writes stop, not
        // once per write: its earlier verdicts on that author go.
        if refusal.reason == RefusalReason::Revoked {
            for held in verdicts_of(&candidate, &entries, &refusal.author, &entry)? {
                candidate
                    .delete(&entries, &held)
                    .map_err(|e| e.to_string())?;
            }
        }
        super::commit_governance(&mut candidate, super::now_secs(now), None, key)?;
        let candidate = crate::cached_document::CachedDocument::written_on(
            self.peer.core.workspace_doc.as_ref(),
            candidate,
        );
        self.peer.core.workspace_doc = Some(candidate);
        Ok(true)
    }

    /// Forget this device's verdicts on `author`'s `app`/`record` writes up to
    /// `up_to_seq`: the write it refused, or a later one of the same author,
    /// landed. Answers whether the workspace changed.
    ///
    /// # Errors
    /// As [`Self::record_own_write_refusal`].
    pub fn clear_own_write_refusal(
        self,
        caller: &tilo_user_identity::DeviceCert,
        app: &str,
        record: &str,
        author: [u8; 32],
        up_to_seq: u64,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        self.settle_own_refusals(caller, (app, record), author, (key, now), |held| {
            (held.seq <= up_to_seq).then(Vec::new)
        })
    }

    /// Rewrite this device's verdicts on `author`'s writes of `record` of `app`: each verdict
    /// `settle` answers names only the changes it answers, and goes when it answers none. Answers
    /// whether the workspace changed.
    fn settle_own_refusals(
        self,
        caller: &tilo_user_identity::DeviceCert,
        at: (&str, &str),
        author: [u8; 32],
        (key, now): (&dyn DeviceSigner, SystemTime),
        mut settle: impl FnMut(&WriteRefusal) -> Option<Vec<[u8; 32]>>,
    ) -> Result<bool, String> {
        let row =
            super::device_rows::person_row_key(&caller.user_public_key, &caller.device_public_key);
        // Most writes that land were never refused: the verdicts are looked for in the governance
        // as held, and the governance is copied to be written only when one changes.
        let Some(held) = self.peer.core.workspace_doc.as_deref() else {
            return Ok(false);
        };
        let mut settled = Vec::new();
        for (entry, mut refusal) in refusals_in_row(held, &row, at, &author) {
            match settle(&refusal) {
                Some(changes) if changes.is_empty() => settled.push((entry, None)),
                Some(changes) if changes != refusal.changes => {
                    refusal.changes = changes;
                    refusal.at_ns = now_ns(now);
                    refusal.sign(key)?;
                    let bytes =
                        postcard::to_allocvec(&refusal).map_err(|error| error.to_string())?;
                    settled.push((entry, Some(bytes)));
                }
                _ => {}
            }
        }
        if settled.is_empty() {
            return Ok(false);
        }
        let Some(mut candidate) = self.own_row_candidate(caller, key, now)? else {
            return Ok(false);
        };
        let Some(entries) = map_at(&candidate, &ROOT, WORKSPACE_WRITE_REFUSALS_KEY)
            .and_then(|rows| map_at(&candidate, &rows, &row))
        else {
            return Ok(false);
        };
        for (entry, bytes) in settled {
            match bytes {
                Some(bytes) => candidate.put(&entries, &entry, ScalarValue::Bytes(bytes)),
                None => candidate.delete(&entries, &entry),
            }
            .map_err(|e| e.to_string())?;
        }
        super::commit_governance(&mut candidate, super::now_secs(now), None, key)?;
        let candidate = crate::cached_document::CachedDocument::written_on(
            self.peer.core.workspace_doc.as_ref(),
            candidate,
        );
        self.peer.core.workspace_doc = Some(candidate);
        Ok(true)
    }

    /// File this device's verdict on the write `message` carried, which it
    /// refused as `refused` says: the fact names the route, the write's author
    /// and sequence, the changes that write would have brought here, and the
    /// refusal. Answers whether the workspace changed.
    ///
    /// # Errors
    /// As [`Self::record_own_write_refusal`], and for a message that is no
    /// document write or workspace changes.
    pub fn refuse_write(
        self,
        caller: &tilo_user_identity::DeviceCert,
        message: &NeighbourMsg,
        refused: &crate::AdmissionError,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        match message {
            NeighbourMsg::AppDocument {
                app_id,
                document_id,
                envelope,
                ..
            } => {
                self.refuse_signed_write(caller, (app_id, document_id), envelope, refused, key, now)
            }
            NeighbourMsg::SyncResp { changes, .. } => {
                self.refuse_removed_writes(caller, changes, refused, key, now)
            }
            _ => Err("a refused write is a document or the workspace's".into()),
        }
    }

    /// [`Self::refuse_write`] for workspace changes: one verdict for each device the workspace
    /// marks removed whose changes among `changes` it does not hold. A held removal holds all it
    /// had seen, so those are changes its removal had not seen, which nothing takes in; the
    /// verdict names them where the device's person reads why. Answers whether one was filed.
    ///
    /// # Errors
    /// As [`Self::record_own_write_refusal`].
    fn refuse_removed_writes(
        self,
        caller: &tilo_user_identity::DeviceCert,
        changes: &[Vec<u8>],
        refused: &crate::AdmissionError,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let Some(doc) = self.peer.core.workspace_doc.as_deref() else {
            return Ok(false);
        };
        let mut unseen = std::collections::BTreeMap::<[u8; 32], Vec<[u8; 32]>>::new();
        for change in changes
            .iter()
            .filter_map(|bytes| automerge::Change::try_from(bytes.as_slice()).ok())
        {
            if let Some(author) = crate::workspace::signature::signer_of(&change)
                && doc
                    .committed_document()
                    .get_change_by_hash(&change.hash())
                    .is_none()
                && crate::workspace::signer_row(doc, &author).is_some_and(|row| row.removed)
            {
                unseen.entry(author).or_default().push(change.hash().0);
            }
        }
        let mut filed = false;
        for (author, changes) in unseen {
            let mut refusal = WriteRefusal {
                workspace: self.peer.core.workspace.clone(),
                app: String::new(),
                record: String::new(),
                author,
                seq: 0,
                operation: String::new(),
                changes,
                reason: refused.reason(),
                detail: refused.to_string(),
                by: caller.device_public_key,
                at_ns: now_ns(now),
                signature: Vec::new(),
            };
            refusal.sign(key)?;
            filed |= self
                .peer
                .workspace_mut()
                .record_own_write_refusal(caller, &refusal, key, now)?;
        }
        Ok(filed)
    }

    /// [`Self::refuse_write`], for `envelope`, a write of `record` of `app`.
    ///
    /// # Errors
    /// As [`Self::record_own_write_refusal`].
    pub(crate) fn refuse_signed_write(
        self,
        caller: &tilo_user_identity::DeviceCert,
        (app_id, document_id): (&str, &str),
        envelope: &collab_types::SignedOp,
        refused: &crate::AdmissionError,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let changes = self.unheld_changes(app_id, document_id, envelope);
        self.file_write_refusal(
            caller,
            (app_id, document_id),
            (envelope, changes),
            refused,
            key,
            now,
        )
    }

    /// [`Self::refuse_signed_write`] for `changes` of `envelope`, which this device refused after
    /// its copy of the record took the write in: a holder's resource store judges each record a
    /// write changes, and refuses some of them where the workspace's rules took the whole write.
    /// The changes the route holds are those refused all the same, so the verdict names them as
    /// the store refused them.
    ///
    /// # Errors
    /// As [`Self::record_own_write_refusal`].
    pub fn refuse_changes(
        self,
        caller: &tilo_user_identity::DeviceCert,
        (app_id, document_id): (&str, &str),
        (envelope, changes): (&collab_types::SignedOp, Vec<[u8; 32]>),
        refused: &crate::AdmissionError,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        self.file_write_refusal(
            caller,
            (app_id, document_id),
            (envelope, changes),
            refused,
            key,
            now,
        )
    }

    /// File this device's verdict `refused` on `envelope`, naming `changes`. On a store's
    /// document each refused write is its own verdict, under its own reason: a store judges each
    /// record a write changes, and what it refused of one write says nothing of another.
    fn file_write_refusal(
        self,
        caller: &tilo_user_identity::DeviceCert,
        (app_id, document_id): (&str, &str),
        (envelope, changes): (&collab_types::SignedOp, Vec<[u8; 32]>),
        refused: &crate::AdmissionError,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        // A verdict is filed in the workspace that refused the change, which is where its author
        // sent it and reads it, whether or not the document names that workspace: a change of
        // another workspace's document sent here is refused here, and the author is told there.
        let mut refusal = WriteRefusal {
            workspace: self.peer.core.workspace.clone(),
            app: app_id.to_owned(),
            record: document_id.to_owned(),
            author: *envelope.author.as_bytes(),
            seq: envelope.seq,
            operation: format!("{}:{}", envelope.artifact.0, envelope.seq),
            changes,
            reason: refused.reason(),
            detail: refused.to_string(),
            by: caller.device_public_key,
            at_ns: now_ns(now),
            signature: Vec::new(),
        };
        refusal.sign(key)?;
        self.record_own_write_refusal(caller, &refusal, key, now)
    }

    /// [`Self::clear_landed_write`] while a store still lacks `lacking` of the changes this
    /// device's verdicts name: each names only those, as the store took the others since, and a
    /// verdict whose changes the store all took goes.
    ///
    /// # Errors
    /// As [`Self::record_own_write_refusal`].
    pub fn narrow_landed_write(
        self,
        caller: &tilo_user_identity::DeviceCert,
        message: &NeighbourMsg,
        lacking: &[[u8; 32]],
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = message
        else {
            return Ok(false);
        };
        let at = (app_id.as_str(), document_id.as_str());
        let author = *envelope.author.as_bytes();
        self.settle_own_refusals(caller, at, author, (key, now), |held| {
            (held.seq <= envelope.seq).then(|| {
                let mut changes = held.changes.clone();
                changes.retain(|change| lacking.contains(change));
                changes
            })
        })
    }

    /// Clear this device's verdicts on the writes of `message`'s route up to
    /// its sequence: the write it refused, or a later one of the same author,
    /// landed. Answers whether the workspace changed.
    ///
    /// # Errors
    /// As [`Self::clear_own_write_refusal`].
    pub fn clear_landed_write(
        self,
        caller: &tilo_user_identity::DeviceCert,
        message: &NeighbourMsg,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = message
        else {
            return Ok(false);
        };
        self.clear_own_write_refusal(
            caller,
            app_id,
            document_id,
            *envelope.author.as_bytes(),
            envelope.seq,
            key,
            now,
        )
    }

    /// The changes of a write this device does not hold on its route, as their
    /// hashes: what the author's history joins a verdict to. A sealed write's
    /// payload is its author's ciphertext, so the changes it claims are the
    /// ones named, and one claiming none names the changes of its payload. A
    /// whole-document snapshot names the writes it brings, never the ones
    /// already here.
    fn unheld_changes(
        &self,
        app: &str,
        record: &str,
        envelope: &collab_types::SignedOp,
    ) -> Vec<[u8; 32]> {
        let mut changes: Vec<[u8; 32]> = envelope.claims.iter().map(|claim| claim.change).collect();
        if changes.is_empty() {
            changes = change_hashes(&envelope.payload);
        }
        let Some(held) = self.peer.core.documents.get(&super::Route {
            app: app.into(),
            record: record.into(),
        }) else {
            return changes;
        };
        // A copy shares the document until asked to change it, so reading every
        // change it holds costs a pointer copy.
        let mut held = held.doc.clone();
        let held: BTreeSet<[u8; 32]> = held
            .get_changes(&[])
            .iter()
            .map(|change| change.hash().0)
            .collect();
        changes.retain(|hash| !held.contains(hash));
        changes
    }

    /// The workspace as `caller`, this device, writes its own rows into it (its refusals, the
    /// checkpoints it checked): under its actor, once its certificate and read permission hold
    /// and `key` is its own.
    pub(super) fn own_row_candidate(
        &self,
        caller: &tilo_user_identity::DeviceCert,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<Option<AutoCommit>, String> {
        if key.device_public_key() != caller.device_public_key {
            return Err("a refusal is signed by its recorder's own device".into());
        }
        if self
            .peer
            .certificate(&caller.device_public_key, now)
            .map_err(|error| error.to_string())?
            != caller
        {
            return Err("refusal recorder is not exact current admitted evidence".into());
        }
        let member = self.peer.membership(caller.device_public_key, now)?;
        if !member.allows(
            &tilo_action_policy::TreePath::workspace(&self.peer.core.workspace),
            tilo_action_types::ActionKind::Read,
            now,
        ) {
            return Err("refusal recorder cannot currently read this workspace".into());
        }
        let Some(workspace) = self.peer.core.workspace_doc.as_deref() else {
            return Ok(None);
        };
        let mut candidate = workspace.clone();
        candidate.set_actor(self.peer.workspace_actor_for(&caller.device_public_key));
        Ok(Some(candidate))
    }
}

#[cfg(test)]
mod reach_tests {
    use super::*;

    /// A view reads one record's refusals among 10k the workspace holds on its others: the row
    /// is read only where that record's verdicts sort, so even 10k signed copies of its own
    /// verdict, held under other records, are never read as its.
    #[test]
    fn one_records_refusals_read_none_of_ten_thousand_held_on_others() {
        let (mut peer, key, _, _, now) = crate::fixture::seeded();
        let cert = crate::fixture::certificate_of(&peer, &key);
        let op = collab_types::SignedOp::new_unsigned(
            Vec::new(),
            collab_types::ArtifactId::new(),
            collab_types::Ed25519PublicKey::from_bytes([1; 32]),
            collab_types::AttestationId::new(),
            collab_types::OpKind::Change,
            now,
            1,
        );
        let (at, no) = (
            ("test.app", "tab:1"),
            crate::AdmissionError::forbidden("no"),
        );
        let filed =
            peer.workspace_mut()
                .refuse_changes(&cert, at, (&op, vec![[7; 32]]), &no, &key, now);
        assert_eq!(filed, Ok(true));
        let doc = &mut **peer.core.workspace_doc.as_mut().unwrap();
        let rows = map_at(doc, &ROOT, WORKSPACE_WRITE_REFUSALS_KEY).unwrap();
        let entries = map_at(doc, &rows, &doc.keys(&rows).next().unwrap()).unwrap();
        let key = |record: &str| format!("test.app:{record}:{}", hex::encode([1; 32]));
        let ours = doc
            .get(&entries, key("tab:1"))
            .unwrap()
            .unwrap()
            .0
            .into_scalar()
            .unwrap();
        for other in 0..10_000 {
            doc.put(&entries, key(&format!("tab:x{other}")), ours.clone())
                .unwrap();
        }
        assert_eq!(peer.workspace().write_refusals_of(at, [1; 32]).len(), 1);
        assert_eq!(
            peer.workspace().write_refusals().len(),
            10_001,
            "the others are held"
        );
        // The record's own verdict, its signature broken, is not read as its.
        let automerge::ScalarValue::Bytes(mut forged) = ours else {
            panic!("a verdict is kept as bytes")
        };
        *forged.last_mut().unwrap() ^= 0xff;
        let doc = &mut **peer.core.workspace_doc.as_mut().unwrap();
        doc.put(&entries, key("tab:1"), forged).unwrap();
        assert_eq!(peer.workspace().write_refusals_of(at, [1; 32]), []);
    }
}
